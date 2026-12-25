//! OGSTv2 derived index. Storage grows with the journal, memory does not.
//! Each supervisor quantum observes at most eight directory entries and reads
//! one journal page. Only changed pages are decoded. A final authenticated
//! header publishes the index; interrupted mutations force a bounded rebuild.
use super::*;
use crate::{
    communication_store::{CommunicationPage, CommunicationPageCursor, CommunicationScanManifest},
    private_collection::{Change, PrivateCollection},
};
use gen_storage::collection::{RecordInfo, RecordKey};

const COLLECTION: PrivateCollection = PrivateCollection {
    owner: OWNER,
    slot: 0,
};
const HEADER_KEY: RecordKey = RecordKey([0; 16]);
const BUCKET: u8 = 1;
const ORDER: u8 = 2;
const PAGE: u8 = 3;
const COLLISIONS: usize = 8;
const HEADER_BYTES: usize = 56;
const PAGE_BYTES: usize = 16 + journal::PAGE_RECORDS * WIRE;
const BUCKET_BYTES: usize = 8 + COLLISIONS * WIRE;
const EMPTY_INFO: RecordInfo = RecordInfo {
    key: HEADER_KEY,
    revision: 0,
    length: 0,
};
#[derive(Clone, Copy, Eq, PartialEq)]
enum Stage {
    Clear,
    Scan,
    Ready,
}
pub(crate) struct Index {
    manifest: CommunicationScanManifest,
    stage: Stage,
    work: u64,
    cursor: Option<CommunicationPageCursor>,
    pages: [Option<CommunicationPage>; journal::SCAN_PAGES],
    position: usize,
    exhausted: bool,
    after: u64,
}
// No all-pages directory, all-conversations vector or private body is cached.
const _: () = assert!(core::mem::size_of::<Index>() <= 512);
impl Drop for Index {
    fn drop(&mut self) {
        self.manifest.scope.zeroize();
        self.manifest.revision.zeroize();
        self.work.zeroize();
        self.after.zeroize();
        self.pages.fill(None);
        self.clear_cursor();
    }
}
impl Index {
    fn clear_cursor(&mut self) {
        if let Some(cursor) = self.cursor.as_mut() {
            cursor.clear();
        }
        self.cursor = None;
    }
    pub(super) fn pending(&self) -> Option<CommunicationWork> {
        (self.stage != Stage::Ready).then_some(CommunicationWork {
            id: self.work,
            revision: self.manifest.revision,
        })
    }
    fn new(manifest: CommunicationScanManifest, stage: Stage, work: u64) -> Self {
        Self {
            manifest,
            stage,
            work,
            cursor: None,
            pages: [None; journal::SCAN_PAGES],
            position: 0,
            exhausted: false,
            after: 0,
        }
    }
    fn restart(&mut self) {
        self.stage = Stage::Clear;
        self.clear_cursor();
        self.pages.fill(None);
        self.position = 0;
        self.exhausted = false;
        self.after = 0;
    }
}
fn numbered(kind: u8, value: u64) -> RecordKey {
    let mut key = [0; 16];
    key[0] = kind;
    key[1..9].copy_from_slice(&value.to_be_bytes());
    RecordKey(key)
}
fn key_number(key: RecordKey, kind: u8) -> Result<u64, AppError> {
    if key.0[0] != kind || key.0[9..] != [0; 7] {
        return Err(AppError::Invalid);
    }
    Ok(u64::from_be_bytes(
        key.0[1..9].try_into().map_err(|_| AppError::Invalid)?,
    ))
}
fn bucket(hash: &[u8; 32]) -> RecordKey {
    let mut key = [0; 16];
    key[0] = BUCKET;
    key[1..].copy_from_slice(&hash[..15]);
    RecordKey(key)
}
fn header(manifest: CommunicationScanManifest, ready: bool) -> Zeroizing<[u8; HEADER_BYTES]> {
    let mut out = Zeroizing::new([0; HEADER_BYTES]);
    out[..8].copy_from_slice(b"OGCI\x02\0\0\0");
    out[8..40].copy_from_slice(&manifest.scope);
    out[40..48].copy_from_slice(&manifest.revision.to_le_bytes());
    out[48] = u8::from(ready);
    out
}
fn is_message(record: &JournalRecord) -> bool {
    matches!(
        record.kind,
        journal::Kind::IncomingSms
            | journal::Kind::OutgoingSms
            | journal::Kind::IncomingMms
            | journal::Kind::OutgoingMms
    )
}
fn read_meta(bytes: &[u8]) -> Result<Meta, AppError> {
    if bytes.len() != WIRE {
        return Err(AppError::Invalid);
    }
    let mut key = [0; 32];
    key.copy_from_slice(&bytes[..32]);
    let id = u64::from_le_bytes(bytes[32..].try_into().map_err(|_| AppError::Invalid)?);
    if id == 0 {
        return Err(AppError::Invalid);
    }
    Ok(Meta { key, id })
}
fn put_meta(out: &mut [u8], entry: &Meta) {
    out[..32].copy_from_slice(&entry.key);
    out[32..40].copy_from_slice(&entry.id.to_le_bytes());
}
impl<D: BlockDevice> Runtime<D> {
    fn paged_index_open(
        &mut self,
        manifest: CommunicationScanManifest,
    ) -> Result<Box<Index>, AppError> {
        let saved = match self.private_collection_read(COLLECTION, HEADER_KEY) {
            Ok(member) => Some(member),
            Err(AppError::NotFound) => None,
            Err(error) => return Err(error),
        };
        let valid = saved.as_ref().is_some_and(|m| {
            let b = &m.bytes;
            b.len() == HEADER_BYTES
                && &b[..8] == b"OGCI\x02\0\0\0"
                && b[8..40] == manifest.scope
                && b[48] <= 1
                && b[49..] == [0; 7]
        });
        let ready = valid && saved.as_ref().is_some_and(|m| m.bytes[48] == 1);
        let current = ready
            && saved
                .as_ref()
                .is_some_and(|m| m.bytes[40..48] == manifest.revision.to_le_bytes());
        if current {
            return Ok(Box::new(Index::new(
                manifest,
                Stage::Ready,
                saved.as_ref().map_or(1, |m| m.revision),
            )));
        }
        let bytes = header(manifest, false);
        let work =
            self.private_collection_write(COLLECTION, &[Change::Put(HEADER_KEY, &bytes[..])])?;
        Ok(Box::new(Index::new(
            manifest,
            if ready { Stage::Scan } else { Stage::Clear },
            work,
        )))
    }
    /// A new seek is deliberate: mutations invalidate storage cursors. The
    /// retained selector is a stable key, while each read authenticates today's
    /// collection revision and the current private scope.
    fn paged_index_scan(
        &mut self,
        after: RecordKey,
        output: &mut [RecordInfo],
    ) -> Result<usize, AppError> {
        let cursor = self.private_collection_cursor_after(COLLECTION, after)?;
        self.private_collection_scan(COLLECTION, Some(cursor), output)
            .map(|(n, _)| n)
    }
    fn paged_index_next_page(&mut self, after: u64) -> Result<Option<CommunicationPage>, AppError> {
        let mut info = [EMPTY_INFO; 1];
        if self.paged_index_scan(numbered(PAGE, after), &mut info)? == 0 || info[0].key.0[0] != PAGE
        {
            return Ok(None);
        }
        let raw = key_number(info[0].key, PAGE)?;
        let id = journal::CommunicationPageId::from_raw(raw).ok_or(AppError::Invalid)?;
        // The source revision is encrypted inside this member, not its storage
        // transaction revision. Only the caller that needs it decrypts it.
        Ok(Some(CommunicationPage { id, revision: 0 }))
    }
    fn paged_index_update_head(&mut self, entry: &Meta) -> Result<(), AppError> {
        let mut bytes = Zeroizing::new([0; BUCKET_BYTES]);
        let key = bucket(&entry.key);
        let mut count = 0;
        match self.private_collection_read(COLLECTION, key) {
            Ok(member) => {
                if member.bytes.len() != BUCKET_BYTES {
                    return Err(AppError::Invalid);
                }
                bytes.copy_from_slice(&member.bytes);
                count = usize::from(bytes[0]);
                if count > COLLISIONS || bytes[1..8] != [0; 7] {
                    return Err(AppError::Invalid);
                }
            }
            Err(AppError::NotFound) => {}
            Err(error) => return Err(error),
        }
        let mut selected = None;
        let mut old = None;
        for i in 0..count {
            let value = read_meta(&bytes[8 + i * WIRE..8 + (i + 1) * WIRE])?;
            if bucket(&value.key) != key {
                return Err(AppError::Invalid);
            }
            if value.key == entry.key {
                if selected.is_some() {
                    return Err(AppError::Invalid);
                }
                if value.id >= entry.id {
                    return Ok(());
                }
                selected = Some(i);
                old = Some(value.id);
            }
        }
        let selected = match selected {
            Some(i) => i,
            None if count < COLLISIONS => {
                let i = count;
                count += 1;
                bytes[0] = count as u8;
                i
            }
            None => return Err(AppError::Capacity),
        };
        put_meta(
            &mut bytes[8 + selected * WIRE..8 + (selected + 1) * WIRE],
            entry,
        );
        let mut order = Zeroizing::new([0; WIRE]);
        put_meta(&mut order[..], entry);
        let put_bucket = Change::Put(key, &bytes[..]);
        let put_order = Change::Put(numbered(ORDER, !entry.id), &order[..]);
        if let Some(id) = old {
            self.private_collection_write(
                COLLECTION,
                &[put_bucket, Change::Remove(numbered(ORDER, !id)), put_order],
            )?;
        } else {
            self.private_collection_write(COLLECTION, &[put_bucket, put_order])?;
        }
        Ok(())
    }
    fn paged_index_page(
        &mut self,
        index: &mut Index,
        page: CommunicationPage,
    ) -> Result<(), AppError> {
        if self
            .paged_index_next_page(index.after)?
            .is_some_and(|old| old.id < page.id)
        {
            index.restart();
            return Ok(());
        }
        let key = numbered(PAGE, page.id.get());
        let previous = match self.private_collection_read(COLLECTION, key) {
            Ok(member) => Some(member),
            Err(AppError::NotFound) => None,
            Err(error) => return Err(error),
        };
        if let Some(previous) = previous.as_ref() {
            let b = &previous.bytes;
            if b.len() != PAGE_BYTES
                || usize::from(b[8]) > journal::PAGE_RECORDS
                || b[9..16] != [0; 7]
            {
                return Err(AppError::Invalid);
            }
            if b[..8] == page.revision.to_le_bytes() {
                index.after = page.id.get();
                return Ok(());
            }
        }
        let records = self.read_communication_scan_page(&index.manifest, page)?;
        let mut out = Zeroizing::new([0; PAGE_BYTES]);
        out[..8].copy_from_slice(&page.revision.to_le_bytes());
        let mut count = 0;
        for record in records.iter().filter(|record| is_message(record)) {
            if count == journal::PAGE_RECORDS {
                return Err(AppError::Capacity);
            }
            let entry = Meta {
                key: super::key(record),
                id: record.id.value(),
            };
            put_meta(&mut out[16 + count * WIRE..16 + (count + 1) * WIRE], &entry);
            count += 1;
        }
        out[8] = count as u8;
        if let Some(previous) = previous.as_ref() {
            for bytes in previous.bytes[16..]
                .chunks_exact(WIRE)
                .take(usize::from(previous.bytes[8]))
            {
                let old = read_meta(bytes)?;
                if !out[16..]
                    .chunks_exact(WIRE)
                    .take(count)
                    .any(|bytes| bytes[..32] == old.key && bytes[32..] == old.id.to_le_bytes())
                {
                    // Deletion or peer/SIM correction can invalidate a maximum.
                    // Rebuild rather than retain a misleading conversation head.
                    index.restart();
                    return Ok(());
                }
            }
        }
        for bytes in out[16..].chunks_exact(WIRE).take(count) {
            self.paged_index_update_head(&read_meta(bytes)?)?;
        }
        self.private_collection_write(COLLECTION, &[Change::Put(key, &out[..])])?;
        index.after = page.id.get();
        Ok(())
    }
    fn paged_index_step(&mut self, index: &mut Index) -> Result<(), AppError> {
        self.checkpoint()?;
        match index.stage {
            Stage::Ready => return Ok(()),
            Stage::Clear => {
                let mut info = [EMPTY_INFO; 8];
                let n = self.paged_index_scan(HEADER_KEY, &mut info)?;
                if n != 0 {
                    let changes: [Change<'_>; 8] =
                        core::array::from_fn(|i| Change::Remove(info[i].key));
                    self.private_collection_write(COLLECTION, &changes[..n])?;
                    return Ok(());
                }
                index.stage = Stage::Scan;
            }
            Stage::Scan => {}
        }
        if index.pages.get(index.position).is_none_or(Option::is_none) && !index.exhausted {
            let batch = self.scan_communication_pages(&index.manifest, index.cursor)?;
            index.pages = batch.pages;
            index.position = 0;
            index.clear_cursor();
            index.cursor = batch.next;
            index.exhausted = batch.next.is_none();
        }
        if let Some(page) = index.pages.get(index.position).copied().flatten() {
            index.position += 1;
            self.paged_index_page(index, page)?;
            return Ok(());
        }
        if self.paged_index_next_page(index.after)?.is_some() {
            index.restart();
            return Ok(());
        }
        // Revalidate the journal immediately before publication; a new message
        // during the quantum cannot lend a fresh revision to an older index.
        if self.communication_scan_manifest()? != index.manifest {
            return Err(AppError::StaleInstance);
        }
        let bytes = header(index.manifest, true);
        self.private_collection_write(COLLECTION, &[Change::Put(HEADER_KEY, &bytes[..])])?;
        index.stage = Stage::Ready;
        Ok(())
    }
    fn paged_index_heads(&mut self, before: Option<u64>) -> Result<[Option<u64>; 9], AppError> {
        let collection_revision = self.private_collection_info(COLLECTION)?.revision;
        let mut out = [None; 9];
        let mut after = before.map_or_else(|| numbered(BUCKET + 1, 0), |id| numbered(ORDER, !id));
        // id u64::MAX maps to order key 0 and must remain visible on first page.
        if before.is_none() {
            after = RecordKey([
                1, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
            ]);
        }
        let mut used = 0;
        'scan: while used < out.len() {
            let mut info = [EMPTY_INFO; 8];
            let n = self.paged_index_scan(after, &mut info[..(out.len() - used).min(8)])?;
            if n == 0 {
                break;
            }
            for info in info.iter().take(n) {
                if info.key.0[0] != ORDER {
                    break 'scan;
                }
                let id = !key_number(info.key, ORDER)?;
                let member = self.private_collection_read(COLLECTION, info.key)?;
                let entry = read_meta(&member.bytes)?;
                if id == 0 || entry.id != id || before.is_some_and(|before| id >= before) {
                    return Err(AppError::Invalid);
                }
                out[used] = Some(id);
                used += 1;
                after = info.key;
            }
        }
        if self.private_collection_info(COLLECTION)?.revision != collection_revision {
            return Err(AppError::StaleInstance);
        }
        Ok(out)
    }
    pub(super) fn paged_conversation_heads(
        &mut self,
        before: Option<(u64, u64)>,
    ) -> Result<Heads, AppError> {
        let manifest = self.communication_scan_manifest()?;
        if before.is_some_and(|(revision, _)| revision != manifest.revision) {
            return Err(AppError::StaleInstance);
        }
        let mut index = match self.conversations.take().and_then(|index| match *index {
            super::Index::Paged(index) if index.manifest == manifest => Some(index),
            _ => None,
        }) {
            Some(index) => index,
            None => self.paged_index_open(manifest)?,
        };
        self.paged_index_step(&mut index)?;
        if index.stage != Stage::Ready {
            self.conversations = Some(Box::new(super::Index::Paged(index)));
            return Err(AppError::Busy);
        }
        let heads = self.paged_index_heads(before.map(|(_, id)| id))?;
        self.checkpoint()?;
        self.conversations = Some(Box::new(super::Index::Paged(index)));
        Ok((heads, manifest.revision, manifest.scope))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metadata_budget_and_order_cover_the_entire_stable_id_domain() {
        extern crate std;
        std::println!(
            "Paged conversation work={} B; source member={} B; collision bucket={} B",
            core::mem::size_of::<Index>(),
            PAGE_BYTES,
            BUCKET_BYTES
        );
        assert!(core::mem::size_of::<Index>() <= 512);
        let ids = [u64::MAX, u64::MAX - 1, 65_536, 2049, 1];
        let keys = ids.map(|id| numbered(ORDER, !id));
        assert!(keys.windows(2).all(|pair| pair[0] < pair[1]));
        for (id, key) in ids.into_iter().zip(keys) {
            assert_eq!(!key_number(key, ORDER).unwrap(), id);
        }
        assert!(keys[0] > RecordKey([1; 16]));
        assert!(keys[4] < numbered(PAGE, 1));
    }
}
