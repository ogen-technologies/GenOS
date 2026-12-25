//! OGSTv2 journal: stable identities, paged payloads and durable replay facts.
//! Each operation publishes record, notice and identity indexes atomically.
use super::*;
mod migration;
use crate::private_collection::PrivateCollection;
use gen_storage::collection::{CollectionId, RecordInfo, RecordKey as MemberKey};
const RECORDS: u32 = 0x20000;
const INTENTS: u32 = 0x20001;
const DEDUP: u32 = 0x20002;
const NOTICES: u32 = 0x20003;
const ACTIVE: u32 = 0x20004;
const META: MemberKey = MemberKey([0; 16]);
fn member(value: u64) -> MemberKey {
    let mut key = [0; 16];
    key[8..].copy_from_slice(&value.to_be_bytes());
    MemberKey(key)
}
fn number(key: MemberKey) -> Result<u64, AppError> {
    if key.0[..8] != [0; 8] {
        return Err(AppError::Invalid);
    }
    Ok(u64::from_be_bytes(
        key.0[8..].try_into().map_err(|_| AppError::Invalid)?,
    ))
}
fn collection(slot: u32) -> PrivateCollection {
    PrivateCollection { owner: OWNER, slot }
}
fn aad(root: ObjectId, key: MemberKey) -> [u8; 32] {
    let mut bytes = [0; 48];
    bytes[..32].copy_from_slice(&root.0);
    bytes[32..].copy_from_slice(&key.0);
    gen_crypto::digest(&bytes)
}
#[derive(Clone, Copy)]
pub(super) struct Meta {
    pub next: u64,
    pub revision: u64,
}
impl Meta {
    fn encode(self) -> [u8; 24] {
        let mut b = [0; 24];
        b[..8].copy_from_slice(b"OGCJ\x03\0\0\0");
        b[8..16].copy_from_slice(&self.next.to_le_bytes());
        b[16..].copy_from_slice(&self.revision.to_le_bytes());
        b
    }
    fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        let mut r = Reader(bytes);
        if r.take(8)? != b"OGCJ\x03\0\0\0" {
            return Err(AppError::Invalid);
        }
        let out = Self {
            next: r.u64()?,
            revision: r.u64()?,
        };
        if !r.0.is_empty() || out.next == 0 || out.next == u64::MAX || out.revision == 0 {
            return Err(AppError::Invalid);
        }
        Ok(out)
    }
}
pub(super) struct IntentFact {
    pub owner: AppId,
    pub intent: IntentId,
    pub status: IntentStatus,
    fingerprint: [u8; 32],
}
impl IntentFact {
    fn encode(&self) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let mut b = Zeroizing::new(vec![0; 136]);
        b[..8].copy_from_slice(b"OGIF\x01\0\0\0");
        b[8..40].copy_from_slice(&self.owner.0);
        b[40..56].copy_from_slice(&self.intent.to_bytes());
        self.status.encode(&mut b[56..104])?;
        b[104..].copy_from_slice(&self.fingerprint);
        Ok(b)
    }
    fn decode(scope: [u8; 32], bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.len() != 136 || &bytes[..8] != b"OGIF\x01\0\0\0" {
            return Err(AppError::Invalid);
        }
        let owner = AppId(bytes[8..40].try_into().map_err(|_| AppError::Invalid)?);
        let intent =
            IntentId::from_bytes(bytes[40..56].try_into().map_err(|_| AppError::Invalid)?)?;
        let status = IntentStatus::decode(&bytes[56..104])?;
        let id = JournalId::from_bytes(&status.journal.ok_or(AppError::Invalid)?)?;
        if id.scope != scope || owner == AppId([0; 32]) || status.phase == IntentPhase::Queued {
            return Err(AppError::Authentication);
        }
        Ok(Self {
            owner,
            intent,
            status,
            fingerprint: bytes[104..].try_into().map_err(|_| AppError::Invalid)?,
        })
    }
}
fn fingerprint(kind: Kind, number: &str, text: &str) -> [u8; 32] {
    let mut b = Zeroizing::new(Vec::with_capacity(3 + number.len() + text.len()));
    b.push(u8::from(kind == Kind::OutgoingSms));
    b.extend_from_slice(&(number.len() as u16).to_le_bytes());
    b.extend_from_slice(number.as_bytes());
    b.extend_from_slice(text.as_bytes());
    gen_crypto::digest(&b)
}
fn state(phase: IntentPhase) -> Result<State, AppError> {
    Ok(match phase {
        IntentPhase::Intent => State::Intent,
        IntentPhase::InFlight => State::InFlight,
        IntentPhase::Submitted => State::Submitted,
        IntentPhase::Delivered => State::Delivered,
        IntentPhase::Failed => State::Failed,
        IntentPhase::Unknown => State::Unknown,
        IntentPhase::Ringing => State::Ringing,
        IntentPhase::Active => State::Active,
        IntentPhase::Ended => State::Ended,
        IntentPhase::Missed => State::Missed,
        IntentPhase::Queued => return Err(AppError::Invalid),
    })
}
struct Change {
    slot: u32,
    key: MemberKey,
    value: Option<Zeroizing<Vec<u8>>>,
}
impl<D: BlockDevice> Runtime<D> {
    pub(super) fn journal_dynamic_mode(&mut self) -> Result<bool, AppError> {
        if self.store.version() != gen_storage::Version::V2 {
            return Ok(false);
        }
        let (_, legacy) = self.journal_scope()?;
        if self.store.contains(legacy) {
            return Ok(false);
        }
        let (_, root) = self.private_scope(OWNER, RECORDS)?;
        if !self.store.contains(root) {
            for page in 0..PAGE_COUNT {
                let (_, old) = self.private_scope(OWNER, page as u32 + 1)?;
                if self.store.contains(old) {
                    return Err(AppError::Storage);
                }
            }
        }
        Ok(true)
    }
    pub(super) fn dynamic_meta(&mut self) -> Result<Meta, AppError> {
        match self.private_collection_read(collection(RECORDS), META) {
            Ok(saved) => Meta::decode(&saved.bytes),
            Err(AppError::NotFound) => match self.private_collection_info(collection(RECORDS)) {
                Err(AppError::NotFound) => {
                    for slot in [INTENTS, DEDUP, NOTICES, ACTIVE] {
                        match self.private_collection_info(collection(slot)) {
                            Err(AppError::NotFound) => {}
                            Err(error) => return Err(error),
                            Ok(_) => return Err(AppError::Storage),
                        }
                    }
                    Ok(Meta {
                        next: 1,
                        revision: 1,
                    })
                }
                _ => Err(AppError::Storage),
            },
            Err(e) => Err(e),
        }
    }
    fn dynamic_root(&mut self, slot: u32) -> Result<CollectionId, AppError> {
        Ok(CollectionId(self.private_scope(OWNER, slot)?.1))
    }
    pub(super) fn dynamic_record(
        &mut self,
        id: JournalId,
    ) -> Result<(u64, JournalRecord), AppError> {
        let (scope, _) = self.journal_scope()?;
        if scope != id.scope || id.value == 0 {
            return Err(AppError::StaleInstance);
        }
        let saved = self.private_collection_read(collection(RECORDS), member(id.value))?;
        let record = decode_record(scope, &saved.bytes)?;
        if record.id != id {
            return Err(AppError::Authentication);
        }
        Ok((saved.revision, record))
    }
    pub(super) fn dynamic_intent(
        &mut self,
        owner: AppId,
        intent: IntentId,
    ) -> Result<Option<IntentFact>, AppError> {
        let (scope, _) = self.journal_scope()?;
        match self.private_collection_read(collection(INTENTS), MemberKey(intent.to_bytes())) {
            Ok(saved) => {
                let fact = IntentFact::decode(scope, &saved.bytes)?;
                if fact.intent != intent {
                    return Err(AppError::Authentication);
                }
                if fact.owner != owner {
                    return Err(AppError::Denied);
                }
                Ok(Some(fact))
            }
            Err(AppError::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }
    pub(crate) fn dynamic_intent_status(
        &mut self,
        owner: AppId,
        intent: IntentId,
    ) -> Result<Option<IntentStatus>, AppError> {
        let fact = match self.dynamic_intent(owner, intent) {
            Err(AppError::Denied) => None,
            result => result?,
        };
        Ok(fact.map(|mut f| {
            f.status.phase =
                public_state(state(f.status.phase).unwrap_or(State::Unknown).historical());
            f.status
        }))
    }
    pub(super) fn dynamic_existing_intent(
        &mut self,
        owner: AppId,
        intent: IntentId,
        request: &Request,
    ) -> Result<Option<SaveIntent>, AppError> {
        let Some(f) = self.dynamic_intent(owner, intent)? else {
            return Ok(None);
        };
        let (kind, number, text) = match request {
            Request::Dial { number } => (Kind::OutgoingCall, number.as_str(), ""),
            Request::Sms { number, text } => (Kind::OutgoingSms, number.as_str(), text.as_str()),
        };
        if f.fingerprint != fingerprint(kind, number, text) {
            return Err(AppError::Invalid);
        }
        Ok(Some(SaveIntent {
            id: JournalId::from_bytes(&f.status.journal.ok_or(AppError::Invalid)?)?,
            created: false,
            state: state(f.status.phase)?,
        }))
    }
    pub(super) fn dynamic_dedup(&mut self, dedup: [u8; 32]) -> Result<Option<u64>, AppError> {
        if dedup == [0; 32] {
            return Ok(None);
        }
        match self.private_collection_read(
            collection(DEDUP),
            MemberKey(dedup[..16].try_into().map_err(|_| AppError::Invalid)?),
        ) {
            Ok(saved) => {
                if saved.bytes.len() != 8 {
                    return Err(AppError::Invalid);
                }
                let value =
                    u64::from_le_bytes(saved.bytes[..].try_into().map_err(|_| AppError::Invalid)?);
                if value == 0 {
                    return Err(AppError::Invalid);
                }
                Ok(Some(value))
            }
            Err(AppError::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }
    fn dynamic_commit(&mut self, changes: Vec<Change>) -> Result<(), AppError> {
        if changes.is_empty() || changes.len() > 40 {
            return Err(AppError::Capacity);
        }
        let (scope, _) = self.journal_scope()?;
        let revision = self
            .store
            .generation()
            .checked_add(1)
            .ok_or(AppError::Capacity)?;
        let mut prepared = Vec::with_capacity(changes.len());
        let mut plan = WritePlan::new();
        for change in changes {
            let root = self.dynamic_root(change.slot)?;
            let encrypted = if let Some(value) = change.value {
                if value.len() > MAX_RECORD_WIRE.max(256) {
                    return Err(AppError::Capacity);
                }
                Some(
                    self.vault
                        .as_mut()
                        .ok_or(AppError::Locked)?
                        .encrypt_scoped(&scope, &aad(root.0, change.key), revision, &value)?,
                )
            } else {
                None
            };
            if let Some(bytes) = &encrypted {
                plan.reserve_member(root, change.key, bytes.len())
                    .map_err(storage)?;
            } else {
                plan.remove_member(root, change.key).map_err(storage)?;
            }
            prepared.push((root, change.key, encrypted));
            self.checkpoint()?;
        }
        self.checkpoint()?;
        let probe = self.operation_probe;
        let result = (|| {
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            if tx.revision() != revision {
                return Err(AppError::StaleInstance);
            }
            for (root, key, value) in prepared {
                if probe.is_some_and(|p| !p()) {
                    return Err(AppError::StaleInstance);
                }
                if let Some(bytes) = value {
                    tx.put_member(root, key, &bytes).map_err(storage)?;
                } else {
                    tx.remove_member(root, key).map_err(storage)?;
                }
            }
            if probe.is_some_and(|p| !p()) {
                return Err(AppError::StaleInstance);
            }
            tx.commit().map_err(storage)
        })();
        if result == Err(AppError::Storage) {
            self.invalidate_private_state();
        }
        result
    }
    fn record_changes(&mut self, record: &JournalRecord) -> Result<Vec<Change>, AppError> {
        let mut changes = vec![Change {
            slot: RECORDS,
            key: member(record.id.value),
            value: Some(encode_record(record)?),
        }];
        if let Some(intent) = record.intent {
            let fact = IntentFact {
                owner: record.owner,
                intent,
                status: IntentStatus {
                    phase: public_state(record.state),
                    journal: Some(record.id.to_bytes()),
                },
                fingerprint: fingerprint(record.kind, record.number.as_str(), record.text.as_str()),
            };
            changes.push(Change {
                slot: INTENTS,
                key: MemberKey(intent.to_bytes()),
                value: Some(fact.encode()?),
            });
        }
        if record.dedup != [0; 16] {
            changes.push(Change {
                slot: DEDUP,
                key: MemberKey(record.dedup),
                value: Some(Zeroizing::new(record.id.value.to_le_bytes().to_vec())),
            });
        }
        if record.intent.is_none() && matches!(record.kind, Kind::OutgoingSms | Kind::OutgoingCall)
        {
            if !record.state.terminal() {
                changes.push(Change {
                    slot: ACTIVE,
                    key: member(record.id.value),
                    value: Some(encode_record(record)?),
                });
            } else {
                match self.private_collection_read(collection(ACTIVE), member(record.id.value)) {
                    Ok(_) => changes.push(Change {
                        slot: ACTIVE,
                        key: member(record.id.value),
                        value: None,
                    }),
                    Err(AppError::NotFound) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        if record.notification_pending {
            changes.push(Change {
                slot: NOTICES,
                key: member(record.id.value),
                value: Some(Zeroizing::new(record.id.value.to_le_bytes().to_vec())),
            });
        }
        Ok(changes)
    }
    pub(super) fn dynamic_append(
        &mut self,
        mut record: JournalRecord,
        dedup: [u8; 32],
    ) -> Result<JournalId, AppError> {
        if let Some(value) = self.dynamic_dedup(dedup)? {
            let (scope, _) = self.journal_scope()?;
            return Ok(JournalId { scope, value });
        }
        let (scope, _) = self.journal_scope()?;
        let mut meta = self.dynamic_meta()?;
        record.id = JournalId {
            scope,
            value: meta.next,
        };
        record.dedup.copy_from_slice(&dedup[..16]);
        record.notification_pending = notice_state(record.kind, record.state);
        meta.next = meta
            .next
            .checked_add(1)
            .filter(|n| *n < u64::MAX)
            .ok_or(AppError::Capacity)?;
        meta.revision = meta.revision.checked_add(1).ok_or(AppError::Capacity)?;
        let mut changes = self.record_changes(&record)?;
        changes.push(Change {
            slot: RECORDS,
            key: META,
            value: Some(Zeroizing::new(meta.encode().to_vec())),
        });
        self.dynamic_commit(changes)?;
        self.update_telephony_cache(&record);
        Ok(record.id)
    }
    pub(super) fn dynamic_update_record(&mut self, record: &JournalRecord) -> Result<(), AppError> {
        let mut meta = self.dynamic_meta()?;
        meta.revision = meta.revision.checked_add(1).ok_or(AppError::Capacity)?;
        let mut changes = self.record_changes(record)?;
        changes.push(Change {
            slot: RECORDS,
            key: META,
            value: Some(Zeroizing::new(meta.encode().to_vec())),
        });
        self.dynamic_commit(changes)?;
        self.update_telephony_cache(record);
        Ok(())
    }
    pub(super) fn dynamic_pending_notice(&mut self) -> Result<Option<JournalId>, AppError> {
        let (scope, _) = self.journal_scope()?;
        let mut item = [RecordInfo {
            key: META,
            revision: 0,
            length: 0,
        }; 1];
        let root = self.dynamic_root(NOTICES)?;
        match self.store.scan_collection(root, None, &mut item) {
            Ok((0, _)) | Err(StoreError::NotFound) => Ok(None),
            Ok(_) => {
                let value = number(item[0].key)?;
                let (_, record) = self.dynamic_record(JournalId { scope, value })?;
                if !record.notification_pending {
                    return Err(AppError::Authentication);
                }
                Ok(Some(record.id))
            }
            Err(e) => Err(storage(e)),
        }
    }
    pub(super) fn dynamic_ack_notice(&mut self, id: JournalId) -> Result<(), AppError> {
        let (_, mut record) = self.dynamic_record(id)?;
        if !record.notification_pending {
            return Ok(());
        }
        record.notification_pending = false;
        let mut meta = self.dynamic_meta()?;
        meta.revision = meta.revision.checked_add(1).ok_or(AppError::Capacity)?;
        let mut changes = self.record_changes(&record)?;
        changes.push(Change {
            slot: NOTICES,
            key: member(id.value),
            value: None,
        });
        changes.push(Change {
            slot: RECORDS,
            key: META,
            value: Some(Zeroizing::new(meta.encode().to_vec())),
        });
        self.dynamic_commit(changes)
    }
    pub(super) fn dynamic_page(&mut self, cursor: Option<Cursor>) -> Result<JournalPage, AppError> {
        let (scope, _) = self.journal_scope()?;
        let meta = self.dynamic_meta()?;
        if cursor.is_some_and(|c| {
            c.scope != scope || c.revision != meta.revision || c.before > meta.next
        }) {
            return Err(AppError::StaleInstance);
        }
        let before = cursor.map_or(meta.next, |c| c.before);
        let root = self.dynamic_root(RECORDS)?;
        let mut info = [RecordInfo {
            key: META,
            revision: 0,
            length: 0,
        }; PAGE_RECORDS];
        let count = match self
            .store
            .scan_collection_reverse(root, Some(member(before)), &mut info)
        {
            Ok(n) => n,
            Err(StoreError::NotFound) => 0,
            Err(e) => return Err(storage(e)),
        };
        let mut page = JournalPage {
            records: Vec::with_capacity(PAGE_RECORDS),
            next: None,
            revision: meta.revision,
        };
        for info in &info[..count] {
            let value = number(info.key)?;
            if value == 0 {
                break;
            }
            let (_, mut record) = self.dynamic_record(JournalId { scope, value })?;
            record.state = record.state.historical();
            page.records.push(record);
        }
        if page.records.len() == PAGE_RECORDS {
            let before = page.records.last().ok_or(AppError::Invalid)?.id.value;
            if before > 1 {
                page.next = Some(Cursor {
                    scope,
                    revision: meta.revision,
                    before,
                });
            }
        }
        Ok(page)
    }
    pub(super) fn dynamic_scan(
        &mut self,
        manifest: &CommunicationScanManifest,
        cursor: Option<CommunicationPageCursor>,
    ) -> Result<CommunicationPageBatch, AppError> {
        let (scope, _) = self.journal_scope()?;
        let meta = self.dynamic_meta()?;
        if scope != manifest.scope
            || meta.revision != manifest.revision
            || cursor.is_some_and(|c| c.scope != scope || c.revision != meta.revision)
        {
            return Err(AppError::StaleInstance);
        }
        let root = self.dynamic_root(RECORDS)?;
        let after = member(cursor.map_or(0, |c| c.after.get()));
        let storage_cursor = match self.store.collection_cursor_after(root, after) {
            Ok(c) => c,
            Err(StoreError::NotFound) => {
                return Ok(CommunicationPageBatch {
                    pages: [None; SCAN_PAGES],
                    next: None,
                });
            }
            Err(e) => return Err(storage(e)),
        };
        let mut info = [RecordInfo {
            key: META,
            revision: 0,
            length: 0,
        }; SCAN_PAGES];
        let (count, next) = self
            .store
            .scan_collection(root, Some(storage_cursor), &mut info)
            .map_err(storage)?;
        let mut pages = [None; SCAN_PAGES];
        for (i, item) in info[..count].iter().enumerate() {
            pages[i] = Some(CommunicationPage {
                id: CommunicationPageId::from_raw(number(item.key)?).ok_or(AppError::Invalid)?,
                revision: item.revision,
            });
        }
        let next = if next.is_some() {
            pages[count - 1].map(|p| CommunicationPageCursor {
                scope,
                revision: meta.revision,
                after: p.id,
            })
        } else {
            None
        };
        Ok(CommunicationPageBatch { pages, next })
    }
}
impl<D: BlockDevice> Runtime<D> {
    pub(super) fn dynamic_mms_update(
        &mut self,
        id: JournalId,
        expected: &[u8],
        envelope: &[u8],
        state: State,
    ) -> Result<(), AppError> {
        let (_, mut record) = self.dynamic_record(id)?;
        if !matches!(record.kind, Kind::IncomingMms | Kind::OutgoingMms)
            || record.tpdu.as_slice() != expected
        {
            return Err(AppError::StaleInstance);
        }
        let reconcile = record.state == State::Unknown
            && matches!(
                (record.kind, state),
                (Kind::IncomingMms, State::Received) | (Kind::OutgoingMms, State::Submitted)
            );
        let received = record.kind == Kind::IncomingMms
            && record.state == State::InFlight
            && state == State::Received;
        if !valid_state(record.kind, state)
            || !(record.state.may_advance_to(state) || reconcile || received)
            || envelope.is_empty()
            || envelope.len() > MAX_TPDU
        {
            return Err(AppError::Invalid);
        }
        if record.state == state && expected == envelope {
            return Ok(());
        }
        record.state = state;
        record.tpdu = Zeroizing::new(envelope.to_vec());
        record.notification_pending |= notice_state(record.kind, state);
        self.dynamic_update_record(&record)
    }
}
impl PendingCache {
    pub(crate) fn negative(&self, owner: AppId, intent: IntentId) -> bool {
        self.negatives.contains(&(owner, intent))
    }
    pub(crate) fn remember_lookup(
        &mut self,
        owner: AppId,
        intent: IntentId,
        status: Option<IntentStatus>,
    ) -> Result<(), AppError> {
        self.negatives.retain(|(o, i)| *o != owner || *i != intent);
        if let Some(status) = status {
            let id = JournalId::from_bytes(&status.journal.ok_or(AppError::Invalid)?)?;
            let e = CachedIntent {
                value: id.value,
                scope: id.scope,
                owner,
                intent,
                state: state(status.phase)?,
            };
            if let Some(old) = self
                .intents
                .iter_mut()
                .find(|e| e.owner == owner && e.intent == intent)
            {
                *old = e;
            } else {
                if self.intents.len() == 128 {
                    self.intents.remove(0);
                }
                self.intents.push(e);
            }
        } else {
            if self.negatives.len() == 128 {
                self.negatives.remove(0);
            }
            self.negatives.push((owner, intent));
        }
        Ok(())
    }
}

impl<D: BlockDevice> Runtime<D> {
    /// Explicit retention of a terminal plain record. Identity indexes remain
    /// durable, so purging a payload cannot make an old intention sendable again.
    /// MMS/multipart owners must first provide their own reference-release protocol.
    pub fn purge_communication_record(&mut self, id: JournalId) -> Result<(), AppError> {
        if !self.journal_dynamic_mode()? {
            return Err(AppError::Unsupported);
        }
        let (_, record) = self.dynamic_record(id)?;
        if !record.state.terminal()
            || record.notification_pending
            || matches!(record.kind, Kind::IncomingMms | Kind::OutgoingMms)
            || (record.kind == Kind::IncomingSms
                && record.tpdu.first().is_some_and(|b| b & 0x40 != 0))
            || self.communication_delivery_reference_pending(id)?
        {
            return Err(AppError::Busy);
        }
        let mut meta = self.dynamic_meta()?;
        meta.revision = meta.revision.checked_add(1).ok_or(AppError::Capacity)?;
        self.dynamic_commit(vec![
            Change {
                slot: RECORDS,
                key: member(id.value),
                value: None,
            },
            Change {
                slot: RECORDS,
                key: META,
                value: Some(Zeroizing::new(meta.encode().to_vec())),
            },
        ])?;
        // Positive intent facts stay valid; derived payload caches do not.
        self.conversations = None;
        self.assembled_sms = None;
        Ok(())
    }
}
impl<D: BlockDevice> Runtime<D> {
    pub(super) fn warm_dynamic_requests(
        &mut self,
        data_scope: gen_system::account::DataScope,
    ) -> Result<(), AppError> {
        self.dynamic_meta()?;
        let mut cache = PendingCache {
            scope: data_scope,
            current_format: true,
            dynamic: true,
            negatives: Vec::with_capacity(128),
            entries: Vec::with_capacity(LEGACY_CAPACITY),
            intents: Vec::with_capacity(128),
        };
        let mut cursor = None;
        let mut info = [RecordInfo {
            key: META,
            revision: 0,
            length: 0,
        }; 8];
        loop {
            let (count, next) =
                match self.private_collection_scan(collection(ACTIVE), cursor, &mut info) {
                    Ok(page) => page,
                    Err(AppError::NotFound) => break,
                    Err(e) => return Err(e),
                };
            for item in &info[..count] {
                self.checkpoint()?;
                let saved = self.private_collection_read(collection(ACTIVE), item.key)?;
                let (scope, _) = self.journal_scope()?;
                let mut record = decode_record(scope, &saved.bytes)?;
                if record.id.value != number(item.key)?
                    || record.intent.is_some()
                    || record.state.terminal()
                {
                    return Err(AppError::Authentication);
                }
                record.state = record.state.historical();
                cache.update(&record)?;
            }
            cursor = next;
            if cursor.is_none() {
                break;
            }
        }
        self.telephony.cache = Some(cache);
        Ok(())
    }
}
