//! Explicit resumable copy/verify/publication. Legacy roots remain authoritative
//! until the final transaction; no physical volume or vault conversion occurs.
use super::*;

const QUANTUM: usize = 4;
struct Migration {
    source: u64,
    next: u64,
    revision: u64,
    total: u64,
    done: u64,
    page: u16,
    offset: u8,
    verify: bool,
}
impl Migration {
    fn encode(&self) -> Zeroizing<Vec<u8>> {
        let mut b = Zeroizing::new(vec![0; 64]);
        b[..8].copy_from_slice(b"OGJM\x01\0\0\0");
        for (n, v) in [self.source, self.next, self.revision, self.total, self.done]
            .into_iter()
            .enumerate()
        {
            b[8 + n * 8..16 + n * 8].copy_from_slice(&v.to_le_bytes());
        }
        b[48..50].copy_from_slice(&self.page.to_le_bytes());
        b[50] = self.offset;
        b[51] = u8::from(self.verify);
        b
    }
    fn decode(b: &[u8]) -> Result<Self, AppError> {
        if b.len() != 64
            || &b[..8] != b"OGJM\x01\0\0\0"
            || b[51] > 1
            || b[52..].iter().any(|v| *v != 0)
        {
            return Err(AppError::Invalid);
        }
        let mut r = Reader(&b[8..48]);
        let m = Self {
            source: r.u64()?,
            next: r.u64()?,
            revision: r.u64()?,
            total: r.u64()?,
            done: r.u64()?,
            page: u16::from_le_bytes([b[48], b[49]]),
            offset: b[50],
            verify: b[51] == 1,
        };
        if m.source == 0
            || m.next == 0
            || m.revision == 0
            || m.done > m.total
            || m.total >= m.next
            || m.page as usize > PAGE_COUNT
            || m.offset as usize >= PAGE_RECORDS
            || (m.page as usize == PAGE_COUNT && m.offset != 0)
        {
            return Err(AppError::Invalid);
        }
        Ok(m)
    }
    fn change(&self) -> Change {
        Change {
            slot: RECORDS,
            key: META,
            value: Some(self.encode()),
        }
    }
}
impl<D: BlockDevice> Runtime<D> {
    /// One bounded copy or verification quantum, then an atomic progress commit.
    /// Returns true only after publication. The caller schedules another pass
    /// and cooperative storage GC on Capacity; this method never compacts inline.
    pub fn migrate_communication_collections_step(&mut self) -> Result<bool, AppError> {
        self.key()?;
        if self.store.version() != gen_storage::Version::V2 {
            return Err(AppError::Unsupported);
        }
        if !self.telephony.idle_for_migration() {
            return Err(AppError::Busy);
        }
        if self.journal_dynamic_mode()? {
            self.dynamic_meta()?;
            return Ok(true);
        }
        let (scope, legacy) = self.journal_scope()?;
        let source = self.store.object_revision(legacy).map_err(storage)?;
        let index = self.journal_index(scope, legacy)?;
        let total = index
            .pages
            .iter()
            .filter(|p| p.revision != 0)
            .try_fold(0u64, |n, p| {
                n.checked_add(p.last - p.first + 1)
                    .ok_or(AppError::Capacity)
            })?;
        let mut progress = match self.private_collection_read(collection(RECORDS), META) {
            Ok(saved) => Migration::decode(&saved.bytes)?,
            Err(AppError::NotFound) => {
                for slot in [RECORDS, INTENTS, DEDUP, NOTICES, ACTIVE] {
                    match self.private_collection_info(collection(slot)) {
                        Err(AppError::NotFound) => {}
                        Err(e) => return Err(e),
                        Ok(_) => return Err(AppError::Storage),
                    }
                }
                let m = Migration {
                    source,
                    next: index.next,
                    revision: index.revision.checked_add(1).ok_or(AppError::Capacity)?,
                    total,
                    done: 0,
                    page: 0,
                    offset: 0,
                    verify: false,
                };
                self.dynamic_commit(vec![m.change()])?;
                return Ok(false);
            }
            Err(e) => return Err(e),
        };
        if progress.source != source
            || progress.next != index.next
            || progress.total != total
            || progress.revision != index.revision.checked_add(1).ok_or(AppError::Capacity)?
        {
            // A supervisor changed the authoritative journal. Never publish a
            // stale copy: explicit abort leaves that newer source untouched.
            return Err(AppError::Busy);
        }
        if progress.page as usize == PAGE_COUNT && progress.verify {
            if progress.done != total
                || self.private_collection_info(collection(RECORDS))?.records != total + 1
            {
                return Err(AppError::Authentication);
            }
            self.publish_communication_migration(legacy, &index, &progress)?;
            self.telephony.cache = None;
            self.conversations = None;
            self.assembled_sms = None;
            return Ok(true);
        }
        let mut records = Vec::with_capacity(QUANTUM);
        while records.len() < QUANTUM && (progress.page as usize) < PAGE_COUNT {
            let slot = progress.page as usize;
            if index.pages[slot].revision == 0 {
                progress.page += 1;
                progress.offset = 0;
                continue;
            }
            self.checkpoint()?;
            let page = self.journal_page(scope, &index, slot)?;
            for (_, bytes) in page.iter().skip(progress.offset as usize) {
                let mut record = decode_record(scope, bytes)?;
                if let Some(keys) = &index.legacy {
                    let key = keys
                        .get(record.id.value as usize - 1)
                        .ok_or(AppError::Invalid)?;
                    record.dedup.copy_from_slice(&key[..16]);
                }
                records.push(record);
                progress.offset += 1;
                progress.done = progress.done.checked_add(1).ok_or(AppError::Capacity)?;
                if records.len() == QUANTUM {
                    break;
                }
            }
            if progress.offset as usize == page.len() {
                progress.page += 1;
                progress.offset = 0;
            }
        }
        let mut changes = Vec::with_capacity(QUANTUM * 5 + 1);
        for record in &records {
            self.checkpoint()?;
            if progress.verify {
                let (_, copied) = self.dynamic_record(record.id)?;
                if *encode_record(record)? != *encode_record(&copied)? {
                    return Err(AppError::Authentication);
                }
                // Verify replay/notification/active indexes too, not just payloads.
                for expected in self.record_changes(record)? {
                    if let Some(value) = expected.value {
                        let saved =
                            self.private_collection_read(collection(expected.slot), expected.key)?;
                        if *saved.bytes != *value {
                            return Err(AppError::Authentication);
                        }
                    }
                }
            } else {
                if let Some(intent) = record.intent
                    && let Some(existing) = self.dynamic_intent(record.owner, intent)?
                    && existing.status.journal != Some(record.id.to_bytes())
                {
                    return Err(AppError::Authentication);
                }
                changes.extend(self.record_changes(record)?);
            }
        }
        if progress.page as usize == PAGE_COUNT && !progress.verify {
            if progress.done != total {
                return Err(AppError::Authentication);
            }
            progress.verify = true;
            progress.page = 0;
            progress.offset = 0;
            progress.done = 0;
        }
        changes.push(progress.change());
        self.dynamic_commit(changes)?;
        Ok(false)
    }

    fn publish_communication_migration(
        &mut self,
        legacy: ObjectId,
        index: &Index,
        m: &Migration,
    ) -> Result<(), AppError> {
        let (scope, _) = self.journal_scope()?;
        let root = self.dynamic_root(RECORDS)?;
        let revision = self
            .store
            .generation()
            .checked_add(1)
            .ok_or(AppError::Capacity)?;
        let clear = Meta {
            next: m.next,
            revision: m.revision,
        }
        .encode();
        let cipher = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .encrypt_scoped(&scope, &aad(root.0, META), revision, &clear)?;
        let mut old = Vec::with_capacity(PAGE_COUNT + 1);
        old.push(legacy);
        for (slot, page) in index.pages.iter().enumerate() {
            if page.revision != 0 {
                old.push(self.private_scope(OWNER, slot as u32 + 1)?.1);
            }
        }
        self.checkpoint()?;
        if self.store.object_revision(legacy).map_err(storage)? != m.source {
            return Err(AppError::Busy);
        }
        let mut plan = WritePlan::new();
        plan.reserve_member(root, META, cipher.len())
            .map_err(storage)?;
        let result = (|| {
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            if tx.revision() != revision {
                return Err(AppError::StaleInstance);
            }
            tx.put_member(root, META, &cipher).map_err(storage)?;
            // Removal and new metadata become visible through the same root.
            for id in old {
                tx.remove(id);
            }
            tx.commit().map_err(storage)
        })();
        if result == Err(AppError::Storage) {
            self.invalidate_private_state();
        }
        result
    }

    /// Abandons only a verified migration staging namespace, keeping all legacy
    /// data authoritative. Caller may restart explicitly after source mutation.
    pub fn abort_communication_collection_migration(&mut self) -> Result<(), AppError> {
        self.key()?;
        if self.store.version() != gen_storage::Version::V2 || self.journal_dynamic_mode()? {
            return Err(AppError::Unsupported);
        }
        let saved = match self.private_collection_read(collection(RECORDS), META) {
            Err(AppError::NotFound) => return Ok(()),
            result => result?,
        };
        Migration::decode(&saved.bytes)?;
        let mut roots = [ObjectId([0; 32]); 5];
        for (i, slot) in [RECORDS, INTENTS, DEDUP, NOTICES, ACTIVE]
            .into_iter()
            .enumerate()
        {
            roots[i] = self.dynamic_root(slot)?.0;
        }
        self.checkpoint()?;
        let result = (|| {
            let mut tx = self
                .store
                .begin_bounded(WritePlan::new())
                .map_err(storage)?;
            for root in roots {
                tx.remove(root);
            }
            tx.commit().map_err(storage)
        })();
        if result == Err(AppError::Storage) {
            self.invalidate_private_state();
        }
        result
    }
}
