//! Encrypted communication journal with retained OGSTv1 pages and native OGSTv2
//! collections. Projection pages stay bounded to eight records.
//! The supervisor must persist intent before sending and reception before ACK.
use super::*;
mod collections;
use alloc::vec;
use gen_app_contract::telephony_request::{IntentId, IntentPhase, IntentStatus, Request};
use gen_storage::{
    ObjectId, WritePlan,
    page::{RecordKey, RecordPage},
};

pub const PAGE_COUNT: usize = 256;
const LEGACY_PAGES: usize = 16;
const LEGACY_CAPACITY: usize = 128;
pub const PAGE_RECORDS: usize = 8;
pub const CAPACITY: usize = PAGE_COUNT * PAGE_RECORDS;
pub const MAX_TEXT: usize = 512;
pub const MAX_TPDU: usize = 256;
const MAX_RECORD_WIRE: usize = 999;
const INDEX_BYTES: usize = 24 + PAGE_COUNT * 34;
const LEGACY_INDEX_BYTES: usize = 4248;
const OWNER: AppId = {
    let mut id = [0; 32];
    id[31] = 251;
    AppId(id)
};
const _: () = assert!(INDEX_BYTES < gen_crypto::MAX_RECORD);
const _: () = assert!(32 + PAGE_RECORDS * (MAX_RECORD_WIRE + 18) <= gen_storage::page::PAGE_BYTES);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct JournalId {
    scope: [u8; 32],
    value: u64,
}
impl JournalId {
    pub const fn value(self) -> u64 {
        self.value
    }
    pub fn to_bytes(self) -> [u8; 40] {
        let mut bytes = [0; 40];
        bytes[..32].copy_from_slice(&self.scope);
        bytes[32..].copy_from_slice(&self.value.to_le_bytes());
        bytes
    }
    /// Decoding does not confer authority: every read checks the active scope.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AppError> {
        let mut reader = Reader(bytes);
        let scope = reader.array()?;
        let value = reader.u64()?;
        if value == 0 || value == u64::MAX {
            return Err(AppError::Invalid);
        }
        if !reader.0.is_empty() || scope == [0; 32] {
            return Err(AppError::Invalid);
        }
        Ok(Self { scope, value })
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    OutgoingSms,
    IncomingSms,
    OutgoingCall,
    IncomingCall,
    OutgoingMms,
    IncomingMms,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Intent,
    InFlight,
    Submitted,
    Delivered,
    Failed,
    Unknown,
    Received,
    Ringing,
    Active,
    Ended,
    Missed,
    PendingDownload,
}
impl State {
    fn historical(self) -> Self {
        match self {
            Self::Intent | Self::InFlight | Self::Ringing | Self::Active => Self::Unknown,
            other => other,
        }
    }
    fn terminal(self) -> bool {
        matches!(
            self,
            Self::Delivered | Self::Failed | Self::Received | Self::Ended | Self::Missed
        )
    }
    /// Shared monotone live-state contract. The service filters delayed modem
    /// projections through this same rule before scheduling durable writes.
    pub fn may_advance_to(self, next: Self) -> bool {
        if self == next {
            return true;
        }
        match self {
            Self::Intent => matches!(next, Self::InFlight | Self::Failed | Self::Unknown),
            Self::InFlight => matches!(
                next,
                Self::Submitted
                    | Self::Delivered
                    | Self::Failed
                    | Self::Unknown
                    | Self::Ringing
                    | Self::Active
                    | Self::Ended
                    | Self::Missed
            ),
            Self::Submitted => matches!(next, Self::Delivered | Self::Failed | Self::Unknown),
            Self::Ringing => matches!(
                next,
                Self::Active | Self::Ended | Self::Missed | Self::Failed | Self::Unknown
            ),
            Self::Active => matches!(next, Self::Ended | Self::Failed | Self::Unknown),
            Self::PendingDownload => matches!(
                next,
                Self::InFlight | Self::Received | Self::Failed | Self::Unknown
            ),
            // Reconciliation may confirm a terminal outcome, never retry or
            // resurrect an operation whose submission is no longer known.
            Self::Unknown => matches!(
                next,
                Self::Delivered | Self::Failed | Self::Ended | Self::Missed
            ),
            _ => false,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimestampKind {
    Unknown,
    Monotonic,
    Utc,
}
/// Private record owned by the caller, never a public/locked projection.
/// Retain only for the active view; the owner must drop it on lock/scope change.
pub struct JournalRecord {
    pub id: JournalId,
    /// Authenticated originating app; zero for unsolicited modem records.
    pub owner: AppId,
    pub intent: Option<gen_app_contract::telephony_request::IntentId>,
    pub notification_pending: bool,
    pub timestamp_kind: TimestampKind,
    dedup: [u8; 16],
    pub kind: Kind,
    pub state: State,
    pub subscription: u64,
    pub at: u64,
    pub stable_sim: [u8; 32],
    pub modem_identity: [u8; 32],
    pub number: Text<64>,
    pub text: Zeroizing<alloc::string::String>,
    pub tpdu: Zeroizing<Vec<u8>>,
}
/// Prepared only by the supervisor, never from a syscall. At most 128 entries,
/// each with one owned request, owner and journal id (under 48 KiB on ARM64).
/// Drop of every Request erases its number and message, including Vec removal.
pub(super) struct PendingCache {
    pub(super) scope: gen_system::account::DataScope,
    pub(super) current_format: bool,
    pub(super) dynamic: bool,
    negatives: Vec<(AppId, IntentId)>,
    entries: Vec<CachedRequest>,
    intents: Vec<CachedIntent>,
}
struct CachedRequest {
    id: JournalId,
    owner: AppId,
    request: Request,
    active: bool,
}
impl CachedRequest {
    fn erase(&mut self) {
        match &mut self.request {
            Request::Dial { number } => number.clear(),
            Request::Sms { number, text } => {
                number.clear();
                text.clear();
            }
        }
        self.active = false;
    }
}
struct CachedIntent {
    value: u64,
    scope: [u8; 32],
    owner: AppId,
    intent: IntentId,
    state: State,
}
const _: () = assert!(core::mem::size_of::<CachedRequest>() * LEGACY_CAPACITY <= 48 * 1024);
const _: () = assert!(core::mem::size_of::<CachedIntent>() * CAPACITY <= 208 * 1024);
fn public_state(state: State) -> IntentPhase {
    match state {
        State::Intent => IntentPhase::Intent,
        State::InFlight => IntentPhase::InFlight,
        State::Submitted => IntentPhase::Submitted,
        State::Delivered => IntentPhase::Delivered,
        State::Failed => IntentPhase::Failed,
        State::Unknown => IntentPhase::Unknown,
        State::Ringing => IntentPhase::Ringing,
        State::Active => IntentPhase::Active,
        State::Ended => IntentPhase::Ended,
        State::Missed => IntentPhase::Missed,
        State::Received => IntentPhase::Delivered,
        State::PendingDownload => IntentPhase::Unknown,
    }
}
impl PendingCache {
    pub(super) fn status(&self, owner: AppId, intent: IntentId) -> Option<IntentStatus> {
        self.intents
            .iter()
            .find(|e| e.owner == owner && e.intent == intent)
            .map(|e| IntentStatus {
                phase: public_state(e.state),
                journal: Some(
                    JournalId {
                        scope: e.scope,
                        value: e.value,
                    }
                    .to_bytes(),
                ),
            })
    }

    pub(super) fn matches(&self, owner: AppId, request: &Request) -> bool {
        self.entries.iter().any(|entry| {
            entry.active
                && entry.owner == owner
                && super::telephony::same_request(&entry.request, request)
        })
    }
    fn update(&mut self, record: &JournalRecord) -> Result<(), AppError> {
        if let Some(intent) = record.intent {
            self.negatives
                .retain(|(owner, token)| *owner != record.owner || *token != intent);
            let entry = CachedIntent {
                value: record.id.value,
                scope: record.id.scope,
                owner: record.owner,
                intent,
                state: record.state,
            };
            if let Some(existing) = self
                .intents
                .iter_mut()
                .find(|e| e.owner == record.owner && e.intent == intent)
            {
                if existing.value != entry.value {
                    return Err(AppError::Invalid);
                }
                *existing = entry;
            } else {
                if self.intents.len() == if self.dynamic { 128 } else { CAPACITY } {
                    if self.dynamic {
                        self.intents.remove(0);
                    } else {
                        return Err(AppError::Capacity);
                    }
                }
                self.intents.push(entry);
            }
            return Ok(());
        }
        let position = self.entries.iter().position(|entry| entry.id == record.id);
        if let Some(position) = position {
            self.entries[position].erase();
        }
        if !matches!(record.kind, Kind::OutgoingCall | Kind::OutgoingSms) || record.state.terminal()
        {
            return Ok(());
        }
        // Legacy records without an authenticated owner must not become a
        // permissive false query. A migration/reconciliation is required.
        if record.owner == AppId([0; 32]) {
            return Err(AppError::Unsupported);
        }
        if position.is_none() && self.entries.len() == LEGACY_CAPACITY {
            return Err(AppError::Capacity);
        }
        let request = match record.kind {
            Kind::OutgoingCall => Request::Dial {
                number: record.number,
            },
            Kind::OutgoingSms => Request::Sms {
                number: record.number,
                text: Text::new(record.text.as_str())?,
            },
            _ => return Ok(()),
        };
        request.validate()?;
        let entry = CachedRequest {
            id: record.id,
            owner: record.owner,
            request,
            active: true,
        };
        if let Some(position) = position {
            self.entries[position] = entry;
        } else {
            self.entries.push(entry);
        }
        Ok(())
    }
}
impl Drop for JournalRecord {
    fn drop(&mut self) {
        self.number.clear();
        self.dedup.zeroize();
        self.stable_sim.zeroize();
        self.modem_identity.zeroize();
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cursor {
    scope: [u8; 32],
    revision: u64,
    before: u64,
}
impl Cursor {
    pub fn to_bytes(self) -> [u8; 48] {
        let mut bytes = [0; 48];
        bytes[..32].copy_from_slice(&self.scope);
        bytes[32..40].copy_from_slice(&self.revision.to_le_bytes());
        bytes[40..].copy_from_slice(&self.before.to_le_bytes());
        bytes
    }
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AppError> {
        let mut reader = Reader(bytes);
        let value = Self {
            scope: reader.array()?,
            revision: reader.u64()?,
            before: reader.u64()?,
        };
        if !reader.0.is_empty() || value.scope == [0; 32] || value.revision == 0 || value.before < 2
        {
            return Err(AppError::Invalid);
        }
        Ok(value)
    }
}
pub struct JournalPage {
    pub records: Vec<JournalRecord>,
    pub next: Option<Cursor>,
    pub revision: u64,
}
/// Stable SIM identity must come from the trusted UICC/subscription owner.
/// The modem epoch/receipt sequence must NOT be supplied as stable_sim.
pub struct SaveIntent {
    pub id: JournalId,
    pub created: bool,
    pub state: State,
}
pub struct IncomingSms<'a> {
    pub subscription: u64,
    pub stable_sim: [u8; 32],
    pub modem_identity: [u8; 32],
    pub tpdu: &'a [u8],
    pub origin: &'a str,
    pub text: &'a str,
    pub at: u64,
}
const RECEIVER_SLOT: u32 = 0x10000;
const SPOOL_SLOT: u32 = 0x10100;
pub const SEALED_RECEIPTS: usize = 8;
pub(super) struct ReceiverPublic {
    scope: [u8; 32],
    public: Vec<u8>,
    sealed_private: Vec<u8>,
    writer: gen_crypto::receiver::ReceiptWriter,
    objects: [ObjectId; SEALED_RECEIPTS],
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SealedReceipt {
    pub slot: u8,
}
/// Authenticated directory snapshot for bounded worker-side derived indexes.
pub struct CommunicationManifest {
    pub scope: [u8; 32],
    pub revision: u64,
    pub pages: [u64; PAGE_COUNT],
}
/// Compact directory observation. No array proportional to journal size is
/// exposed to derived indexes; every scan/read revalidates this observation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommunicationScanManifest {
    pub scope: [u8; 32],
    pub revision: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct CommunicationPageId(core::num::NonZeroU64);
impl CommunicationPageId {
    pub const fn from_raw(value: u64) -> Option<Self> {
        match core::num::NonZeroU64::new(value) {
            Some(id) => Some(Self(id)),
            None => None,
        }
    }
    pub const fn get(self) -> u64 {
        self.0.get()
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommunicationPage {
    pub id: CommunicationPageId,
    pub revision: u64,
}
/// Opaque supervisor cursor. A selector never grants access across scope or
/// revision; future collection cursors may change representation internally.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommunicationPageCursor {
    scope: [u8; 32],
    revision: u64,
    after: CommunicationPageId,
}
impl CommunicationPageCursor {
    pub(crate) fn clear(&mut self) {
        self.scope.zeroize();
        self.revision = 0;
        self.after = CommunicationPageId(core::num::NonZeroU64::MIN);
    }
}
pub const SCAN_PAGES: usize = 8;
pub struct CommunicationPageBatch {
    pub pages: [Option<CommunicationPage>; SCAN_PAGES],
    pub next: Option<CommunicationPageCursor>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommunicationChanges {
    Unchanged,
    /// No complete durable delta is available. Reconstruct in bounded batches;
    /// absence of a delta must never be interpreted as absence of deletions.
    ResetRequired,
}
pub struct OutgoingContext {
    pub subscription: u64,
    pub stable_sim: [u8; 32],
    pub modem_identity: [u8; 32],
    pub at: u64,
}
impl Drop for OutgoingContext {
    fn drop(&mut self) {
        self.stable_sim.zeroize();
        self.modem_identity.zeroize();
    }
}
pub struct CallEvent<'a> {
    pub subscription: u64,
    /// Stable identity for this call, supplied by the trusted service journal.
    pub event_identity: [u8; 32],
    pub number: &'a str,
    pub state: State,
    pub at: u64,
}
#[derive(Clone, Copy, Default)]
struct PageMeta {
    revision: u64,
    first: u64,
    last: u64,
    archived: bool,
    notices: u8,
    dedup_filter: u64,
}
struct Index {
    revision: u64,
    next: u64,
    pages: Box<[PageMeta; PAGE_COUNT]>,
    legacy: Option<Box<[[u8; 32]; LEGACY_CAPACITY]>>,
}
impl Default for Index {
    fn default() -> Self {
        Self {
            revision: 0,
            next: 1,
            pages: Box::new([PageMeta::default(); PAGE_COUNT]),
            legacy: None,
        }
    }
}
impl Drop for Index {
    fn drop(&mut self) {
        if let Some(keys) = &mut self.legacy {
            keys.as_mut().zeroize();
        }
    }
}
impl Index {
    fn encode(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(INDEX_BYTES));
        out.extend_from_slice(b"OGCJ\x02\0\0\0");
        out.extend_from_slice(&self.revision.to_le_bytes());
        out.extend_from_slice(&self.next.to_le_bytes());
        for page in self.pages.iter() {
            out.extend_from_slice(&page.revision.to_le_bytes());
            out.extend_from_slice(&page.first.to_le_bytes());
            out.extend_from_slice(&page.last.to_le_bytes());
            out.push(u8::from(page.archived));
            out.push(page.notices);
            out.extend_from_slice(&page.dedup_filter.to_le_bytes());
        }
        out
    }
    fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        let mut reader = Reader(bytes);
        let magic = reader.take(8)?;
        let legacy = magic == b"OGCJ\x01\0\0\0";
        if (!legacy && magic != b"OGCJ\x02\0\0\0")
            || bytes.len()
                != if legacy {
                    LEGACY_INDEX_BYTES
                } else {
                    INDEX_BYTES
                }
        {
            return Err(AppError::Invalid);
        }
        let mut index = Self::default();
        index.revision = reader.u64()?;
        index.next = reader.u64()?;
        if index.revision == 0 || index.next == 0 || (legacy && index.next > 129) {
            return Err(AppError::Invalid);
        }
        if legacy {
            for (slot, page) in index.pages[..LEGACY_PAGES].iter_mut().enumerate() {
                page.revision = reader.u64()?;
                if page.revision != 0 {
                    page.first = (slot * PAGE_RECORDS + 1) as u64;
                    page.last = (page.first + 7).min(index.next - 1);
                }
            }
            let mut keys = Box::new([[0; 32]; LEGACY_CAPACITY]);
            for key in keys.iter_mut() {
                *key = reader.array()?;
            }
            let used = (index.next as usize - 1).div_ceil(PAGE_RECORDS);
            if index.pages[..used].iter().any(|p| p.revision == 0)
                || index.pages[used..].iter().any(|p| p.revision != 0)
                || keys[index.next as usize - 1..]
                    .iter()
                    .any(|k| *k != [0; 32])
            {
                keys.as_mut().zeroize();
                return Err(AppError::Invalid);
            }
            for (i, key) in keys.iter().enumerate() {
                if *key != [0; 32] && keys[..i].contains(key) {
                    keys.as_mut().zeroize();
                    return Err(AppError::Invalid);
                }
            }
            index.legacy = Some(keys);
        } else {
            for page in index.pages.iter_mut() {
                page.revision = reader.u64()?;
                page.first = reader.u64()?;
                page.last = reader.u64()?;
                page.archived = match reader.byte()? {
                    0 => false,
                    1 => true,
                    _ => return Err(AppError::Invalid),
                };
                page.notices = reader.byte()?;
                page.dedup_filter = reader.u64()?;
            }
        }
        for (i, page) in index.pages.iter().enumerate() {
            if page.revision == 0 {
                if page.first != 0
                    || page.last != 0
                    || page.archived
                    || page.notices != 0
                    || page.dedup_filter != 0
                {
                    return Err(AppError::Invalid);
                }
            } else if page.first == 0
                || page.last < page.first
                || page.last >= index.next
                || page.last - page.first >= PAGE_RECORDS as u64
                || index.pages[..i]
                    .iter()
                    .any(|p| p.revision != 0 && p.first <= page.last && page.first <= p.last)
            {
                return Err(AppError::Invalid);
            }
        }
        Ok(index)
    }
    fn locate(&self, id: u64) -> Result<usize, AppError> {
        self.pages
            .iter()
            .position(|p| p.revision != 0 && p.first <= id && id <= p.last)
            .ok_or(AppError::NotFound)
    }
    fn older(&self, before: u64) -> Option<usize> {
        self.pages
            .iter()
            .enumerate()
            .filter(|(_, p)| p.revision != 0 && p.first < before)
            .max_by_key(|(_, p)| p.first)
            .map(|(i, _)| i)
    }
    fn append_slot(&self) -> Result<usize, AppError> {
        if let Some(slot) = self.older(self.next) {
            let p = self.pages[slot];
            if !p.archived && p.last + 1 == self.next && p.last - p.first + 1 < PAGE_RECORDS as u64
            {
                return Ok(slot);
            }
        }
        self.pages
            .iter()
            .position(|p| p.revision == 0)
            .ok_or(AppError::Capacity)
    }
}
fn key(id: u64) -> RecordKey {
    let mut bytes = [0; 16];
    bytes[..8].copy_from_slice(&id.to_be_bytes());
    RecordKey(bytes)
}
fn valid_state(kind: Kind, state: State) -> bool {
    match kind {
        Kind::IncomingSms => state == State::Received,
        Kind::OutgoingSms | Kind::OutgoingMms => matches!(
            state,
            State::Intent
                | State::InFlight
                | State::Submitted
                | State::Delivered
                | State::Failed
                | State::Unknown
        ),
        Kind::IncomingMms => matches!(
            state,
            State::PendingDownload
                | State::InFlight
                | State::Unknown
                | State::Failed
                | State::Received
        ),
        Kind::OutgoingCall | Kind::IncomingCall => matches!(
            state,
            State::Intent
                | State::InFlight
                | State::Ringing
                | State::Active
                | State::Ended
                | State::Missed
                | State::Failed
                | State::Unknown
        ),
    }
}
fn encode_record(record: &JournalRecord) -> Result<Zeroizing<Vec<u8>>, AppError> {
    if !valid_state(record.kind, record.state) || record.tpdu.len() > MAX_TPDU {
        return Err(AppError::Invalid);
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_RECORD_WIRE));
    bytes.extend_from_slice(
        if matches!(record.kind, Kind::IncomingMms | Kind::OutgoingMms) {
            b"OGCE\x04"
        } else {
            b"OGCE\x03"
        },
    );
    bytes.extend_from_slice(&record.id.value.to_le_bytes());
    bytes.extend_from_slice(&record.owner.0);
    bytes.extend_from_slice(&record.intent.map_or([0; 16], |i| i.to_bytes()));
    bytes.push(u8::from(record.notification_pending));
    bytes.push(match record.timestamp_kind {
        TimestampKind::Unknown => 0,
        TimestampKind::Monotonic => 1,
        TimestampKind::Utc => 2,
    });
    bytes.extend_from_slice(&record.dedup);
    bytes.push(match record.kind {
        Kind::OutgoingSms => 0,
        Kind::IncomingSms => 1,
        Kind::OutgoingCall => 2,
        Kind::IncomingCall => 3,
        Kind::OutgoingMms => 4,
        Kind::IncomingMms => 5,
    });
    bytes.push(match record.state {
        State::Intent => 0,
        State::InFlight => 1,
        State::Submitted => 2,
        State::Delivered => 3,
        State::Failed => 4,
        State::Unknown => 5,
        State::Received => 6,
        State::Ringing => 7,
        State::Active => 8,
        State::Ended => 9,
        State::Missed => 10,
        State::PendingDownload => 11,
    });
    bytes.extend_from_slice(&record.subscription.to_le_bytes());
    bytes.extend_from_slice(&record.at.to_le_bytes());
    bytes.extend_from_slice(&record.stable_sim);
    bytes.extend_from_slice(&record.modem_identity);
    for text in [record.number.as_str(), record.text.as_str()] {
        bytes.extend_from_slice(&(text.len() as u16).to_le_bytes());
        bytes.extend_from_slice(text.as_bytes());
    }
    bytes.extend_from_slice(&(record.tpdu.len() as u16).to_le_bytes());
    bytes.extend_from_slice(&record.tpdu);
    if bytes.len() > MAX_RECORD_WIRE {
        return Err(AppError::Capacity);
    }
    Ok(bytes)
}
fn decode_record(scope: [u8; 32], bytes: &[u8]) -> Result<JournalRecord, AppError> {
    if bytes.len() > MAX_RECORD_WIRE {
        return Err(AppError::Invalid);
    }
    let mut reader = Reader(bytes);
    let magic = reader.take(5)?;
    let version4 = magic == b"OGCE\x04";
    let version3 = version4 || magic == b"OGCE\x03";
    let has_owner = version3 || magic == b"OGCE\x02";
    if !has_owner && magic != b"OGCE\x01" {
        return Err(AppError::Invalid);
    }
    let value = reader.u64()?;
    if value == 0 || value == u64::MAX {
        return Err(AppError::Invalid);
    }
    let owner = if has_owner {
        AppId(reader.array()?)
    } else {
        AppId([0; 32])
    };
    let (intent, notification_pending, timestamp_kind, dedup) = if version3 {
        let token = reader.array()?;
        let intent = if token == [0; 16] {
            None
        } else {
            Some(gen_app_contract::telephony_request::IntentId::from_bytes(
                token,
            )?)
        };
        let pending = match reader.byte()? {
            0 => false,
            1 => true,
            _ => return Err(AppError::Invalid),
        };
        let kind = match reader.byte()? {
            0 => TimestampKind::Unknown,
            1 => TimestampKind::Monotonic,
            2 => TimestampKind::Utc,
            _ => return Err(AppError::Invalid),
        };
        (intent, pending, kind, reader.array()?)
    } else {
        (None, false, TimestampKind::Unknown, [0; 16])
    };
    let kind = match reader.byte()? {
        0 => Kind::OutgoingSms,
        1 => Kind::IncomingSms,
        2 => Kind::OutgoingCall,
        3 => Kind::IncomingCall,
        4 if version4 => Kind::OutgoingMms,
        5 if version4 => Kind::IncomingMms,
        _ => return Err(AppError::Invalid),
    };
    let state = match reader.byte()? {
        0 => State::Intent,
        1 => State::InFlight,
        2 => State::Submitted,
        3 => State::Delivered,
        4 => State::Failed,
        5 => State::Unknown,
        6 => State::Received,
        7 => State::Ringing,
        8 => State::Active,
        9 => State::Ended,
        10 => State::Missed,
        11 if version4 => State::PendingDownload,
        _ => return Err(AppError::Invalid),
    };
    let mut record = JournalRecord {
        id: JournalId { scope, value },
        owner,
        intent,
        notification_pending,
        timestamp_kind,
        dedup,
        kind,
        state,
        subscription: reader.u64()?,
        at: reader.u64()?,
        stable_sim: reader.array()?,
        modem_identity: reader.array()?,
        number: Text::EMPTY,
        text: Zeroizing::new(alloc::string::String::new()),
        tpdu: Zeroizing::new(Vec::new()),
    };
    if !valid_state(kind, state) {
        return Err(AppError::Invalid);
    }
    record.number = reader.text()?;
    record.text = reader.message()?;
    let length = reader.u16()? as usize;
    if length > MAX_TPDU {
        return Err(AppError::Invalid);
    }
    record.tpdu = Zeroizing::new(reader.take(length)?.to_vec());
    if !reader.0.is_empty()
        || (matches!(
            kind,
            Kind::IncomingSms | Kind::IncomingMms | Kind::OutgoingMms
        ) && (record.subscription == 0
            || record.stable_sim == [0; 32]
            || record.tpdu.is_empty()))
    {
        return Err(AppError::Invalid);
    }
    Ok(record)
}
struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], AppError> {
        if n > self.0.len() {
            return Err(AppError::Invalid);
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn byte(&mut self) -> Result<u8, AppError> {
        Ok(self.take(1)?[0])
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], AppError> {
        self.take(N)?.try_into().map_err(|_| AppError::Invalid)
    }
    fn u64(&mut self) -> Result<u64, AppError> {
        Ok(u64::from_le_bytes(self.array()?))
    }
    fn u16(&mut self) -> Result<u16, AppError> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    fn text<const N: usize>(&mut self) -> Result<Text<N>, AppError> {
        let n = self.u16()? as usize;
        Text::new(core::str::from_utf8(self.take(n)?).map_err(|_| AppError::Invalid)?)
    }
    fn message(&mut self) -> Result<Zeroizing<alloc::string::String>, AppError> {
        let n = self.u16()? as usize;
        message_text(core::str::from_utf8(self.take(n)?).map_err(|_| AppError::Invalid)?)
    }
}
fn message_text(text: &str) -> Result<Zeroizing<alloc::string::String>, AppError> {
    if text.len() > MAX_TEXT || text.contains('\0') {
        return Err(AppError::Invalid);
    }
    Ok(Zeroizing::new(alloc::string::String::from(text)))
}

fn dedup_filter(key: &[u8]) -> u64 {
    (1u64 << (key[0] & 63)) | (1u64 << (key[1] & 63))
}
fn notice_state(kind: Kind, state: State) -> bool {
    matches!((kind, state), (Kind::IncomingSms, State::Received))
        || matches!(
            (kind, state),
            (Kind::IncomingMms, State::PendingDownload | State::Received)
        )
        || matches!(state, State::Failed | State::Unknown | State::Missed)
}
/// Only the MMS owner constructs this after checking the authenticated protocol
/// checkpoint. The existing journal page is the sole durable association.
pub(super) struct MmsJournal<'a> {
    pub context: OutgoingContext,
    pub outgoing: bool,
    pub peer: &'a str,
    pub subject: &'a str,
    pub envelope: &'a [u8],
    pub dedup: [u8; 32],
}
impl<D: BlockDevice> Runtime<D> {
    pub(super) fn find_mms_journal(
        &mut self,
        dedup: [u8; 32],
    ) -> Result<Option<JournalId>, AppError> {
        let (scope, id) = self.journal_scope()?;
        let index = self.journal_index(scope, id)?;
        Ok(self
            .find_journal_dedup(scope, &index, dedup)?
            .map(|value| JournalId { scope, value }))
    }
    pub(super) fn insert_mms_journal(
        &mut self,
        value: MmsJournal<'_>,
    ) -> Result<JournalId, AppError> {
        self.journal_scope()?;
        if value.context.subscription == 0
            || value.context.stable_sim == [0; 32]
            || value.context.modem_identity == [0; 32]
            || value.dedup == [0; 32]
            || value.envelope.is_empty()
            || value.envelope.len() > MAX_TPDU
        {
            return Err(AppError::Invalid);
        }
        let record = JournalRecord {
            id: JournalId {
                scope: [0; 32],
                value: 0,
            },
            owner: AppId([0; 32]),
            intent: None,
            notification_pending: false,
            timestamp_kind: TimestampKind::Monotonic,
            dedup: [0; 16],
            kind: if value.outgoing {
                Kind::OutgoingMms
            } else {
                Kind::IncomingMms
            },
            state: if value.outgoing {
                State::Intent
            } else {
                State::PendingDownload
            },
            subscription: value.context.subscription,
            at: value.context.at,
            stable_sim: value.context.stable_sim,
            modem_identity: value.context.modem_identity,
            number: Text::new(value.peer)?,
            text: message_text(value.subject)?,
            tpdu: Zeroizing::new(value.envelope.to_vec()),
        };
        self.append_journal(record, value.dedup)
    }
    pub(super) fn commit_mms_journal(
        &mut self,
        record_id: JournalId,
        expected: &[u8],
        envelope: &[u8],
        state: State,
    ) -> Result<(), AppError> {
        if self.journal_dynamic_mode()? {
            return self.dynamic_mms_update(record_id, expected, envelope, state);
        }

        let (scope, id) = self.journal_scope()?;
        if scope != record_id.scope {
            return Err(AppError::StaleInstance);
        }
        let mut index = self.journal_index(scope, id)?;
        let page_number = index.locate(record_id.value)?;
        let mut page = self.journal_page(scope, &index, page_number)?;
        let mut record = decode_record(
            scope,
            page.get(key(record_id.value)).ok_or(AppError::NotFound)?,
        )?;
        if !matches!(record.kind, Kind::IncomingMms | Kind::OutgoingMms)
            || record.tpdu.as_slice() != expected
        {
            return Err(AppError::StaleInstance);
        }
        // A protocol owner may reconcile a persisted uncertain operation from
        // its exact authenticated checkpoint, never from a caller success flag.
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
        page.put(key(record_id.value), &encode_record(&record)?)
            .map_err(storage)?;
        self.commit_journal(scope, id, &mut index, page_number, &page)
    }
    /// Activate public-only reception after an authenticated unlock. Merely
    /// retaining this key grants no permission: the supervisor still checks
    /// cellular policy, subscription identity and its epoch before every call.
    pub fn communication_manifest(&mut self) -> Result<CommunicationManifest, AppError> {
        if self.journal_dynamic_mode()? {
            return Err(AppError::Unsupported);
        }

        let (scope, id) = self.journal_scope()?;
        let index = self.journal_index(scope, id)?;
        Ok(CommunicationManifest {
            scope,
            revision: index.revision,
            pages: core::array::from_fn(|n| index.pages[n].revision),
        })
    }
    pub fn read_communication_slot(
        &mut self,
        manifest: &CommunicationManifest,
        slot: usize,
    ) -> Result<Vec<JournalRecord>, AppError> {
        if self.journal_dynamic_mode()? {
            return Err(AppError::Unsupported);
        }

        if slot >= PAGE_COUNT {
            return Err(AppError::Invalid);
        }
        let (scope, id) = self.journal_scope()?;
        let index = self.journal_index(scope, id)?;
        if scope != manifest.scope
            || index.revision != manifest.revision
            || index.pages[slot].revision != manifest.pages[slot]
        {
            return Err(AppError::StaleInstance);
        }
        if index.pages[slot].revision == 0 {
            return Ok(Vec::new());
        }
        let page = self.journal_page(scope, &index, slot)?;
        let mut records = Vec::with_capacity(PAGE_RECORDS);
        for (_, bytes) in page.iter() {
            let mut record = decode_record(scope, bytes)?;
            record.state = record.state.historical();
            records.push(record);
        }
        self.checkpoint()?;
        Ok(records)
    }
    pub fn communication_scan_manifest(&mut self) -> Result<CommunicationScanManifest, AppError> {
        if self.journal_dynamic_mode()? {
            let (scope, _) = self.journal_scope()?;
            return Ok(CommunicationScanManifest {
                scope,
                revision: self.dynamic_meta()?.revision,
            });
        }

        let (scope, id) = self.journal_scope()?;
        let index = self.journal_index(scope, id)?;
        self.checkpoint()?;
        Ok(CommunicationScanManifest {
            scope,
            revision: index.revision,
        })
    }
    pub fn communication_changes_since(
        &mut self,
        manifest: &CommunicationScanManifest,
        since: u64,
    ) -> Result<CommunicationChanges, AppError> {
        if self.communication_scan_manifest()? != *manifest {
            return Err(AppError::StaleInstance);
        }
        Ok(if since == manifest.revision {
            CommunicationChanges::Unchanged
        } else {
            CommunicationChanges::ResetRequired
        })
    }
    pub fn scan_communication_pages(
        &mut self,
        manifest: &CommunicationScanManifest,
        cursor: Option<CommunicationPageCursor>,
    ) -> Result<CommunicationPageBatch, AppError> {
        if self.journal_dynamic_mode()? {
            return self.dynamic_scan(manifest, cursor);
        }

        let (scope, id) = self.journal_scope()?;
        let index = self.journal_index(scope, id)?;
        if scope != manifest.scope
            || index.revision != manifest.revision
            || cursor.is_some_and(|c| c.scope != scope || c.revision != index.revision)
        {
            return Err(AppError::StaleInstance);
        }
        // V1 adapter only: PageId is independent of record IDs. The collection
        // backend can replace this iteration without altering consumer APIs.
        let after = cursor.map_or(0, |c| c.after.get());
        let mut out = CommunicationPageBatch {
            pages: [None; SCAN_PAGES],
            next: None,
        };
        let mut count = 0;
        for (slot, meta) in index
            .pages
            .iter()
            .enumerate()
            .filter(|(_, p)| p.revision != 0)
        {
            let id = CommunicationPageId::from_raw(slot as u64 + 1).ok_or(AppError::Invalid)?;
            if id.get() <= after {
                continue;
            }
            if count == SCAN_PAGES {
                out.next = out.pages[count - 1].map(|page| CommunicationPageCursor {
                    scope,
                    revision: index.revision,
                    after: page.id,
                });
                break;
            }
            out.pages[count] = Some(CommunicationPage {
                id,
                revision: meta.revision,
            });
            count += 1;
        }
        self.checkpoint()?;
        Ok(out)
    }
    pub fn read_communication_scan_page(
        &mut self,
        manifest: &CommunicationScanManifest,
        page: CommunicationPage,
    ) -> Result<Vec<JournalRecord>, AppError> {
        if self.journal_dynamic_mode()? {
            if self.communication_scan_manifest()? != *manifest {
                return Err(AppError::StaleInstance);
            }
            let (revision, mut record) = self.dynamic_record(JournalId {
                scope: manifest.scope,
                value: page.id.get(),
            })?;
            if revision != page.revision {
                return Err(AppError::StaleInstance);
            }
            record.state = record.state.historical();
            return Ok(vec![record]);
        }

        let (scope, id) = self.journal_scope()?;
        let index = self.journal_index(scope, id)?;
        if scope != manifest.scope || index.revision != manifest.revision {
            return Err(AppError::StaleInstance);
        }
        let slot = usize::try_from(page.id.get() - 1).map_err(|_| AppError::Invalid)?;
        let meta = index.pages.get(slot).ok_or(AppError::Invalid)?;
        if meta.revision == 0 || meta.revision != page.revision {
            return Err(AppError::StaleInstance);
        }
        let stored = self.journal_page(scope, &index, slot)?;
        let mut records = Vec::with_capacity(PAGE_RECORDS);
        for (_, bytes) in stored.iter() {
            let mut record = decode_record(scope, bytes)?;
            record.state = record.state.historical();
            records.push(record);
        }
        self.checkpoint()?;
        Ok(records)
    }
    pub fn prepare_sealed_reception(&mut self) -> Result<(), AppError> {
        self.telephony.receiver = None;
        self.migrate_communication_journal()?;
        let (scope, _) = self.journal_scope()?;
        let (_, id) = self.private_scope(OWNER, RECEIVER_SLOT)?;
        let key = match self.store.read(id).map_err(storage) {
            Ok(saved) => {
                let mut reader = Reader(&saved.bytes);
                if reader.take(8)? != b"OGRK\x01\0\0\0" {
                    return Err(AppError::Invalid);
                }
                let n = reader.u16()? as usize;
                if n != gen_crypto::receiver::PUBLIC_BYTES {
                    return Err(AppError::Invalid);
                }
                let public = reader.take(n)?.to_vec();
                let n = reader.u16()? as usize;
                if n != 112 {
                    return Err(AppError::Invalid);
                }
                let sealed = reader.take(n)?.to_vec();
                if !reader.0.is_empty() {
                    return Err(AppError::Invalid);
                }
                let actual = self
                    .vault
                    .as_mut()
                    .ok_or(AppError::Locked)?
                    .receipt_public_key(&scope, &sealed)?;
                if actual != public {
                    return Err(AppError::Authentication);
                }
                gen_crypto::receiver::ReceiverKey { public, sealed }
            }
            Err(AppError::NotFound) => {
                let key = self
                    .vault
                    .as_mut()
                    .ok_or(AppError::Locked)?
                    .create_receipt_receiver(&scope)?;
                let mut clear = Vec::new();
                clear.extend_from_slice(b"OGRK\x01\0\0\0");
                clear.extend_from_slice(&(key.public.len() as u16).to_le_bytes());
                clear.extend_from_slice(&key.public);
                clear.extend_from_slice(&(key.sealed.len() as u16).to_le_bytes());
                clear.extend_from_slice(&key.sealed);
                let mut plan = WritePlan::new();
                plan.reserve(id, clear.len()).map_err(storage)?;
                self.checkpoint()?;
                let result = (|| {
                    let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
                    tx.put(id, &clear).map_err(storage)?;
                    tx.commit().map_err(storage)
                })();
                if result == Err(AppError::Storage) {
                    self.invalidate_private_state();
                }
                result?;
                key
            }
            Err(error) => return Err(error),
        };
        let mut objects = [ObjectId([0; 32]); SEALED_RECEIPTS];
        for (slot, id) in objects.iter_mut().enumerate() {
            *id = self.private_scope(OWNER, SPOOL_SLOT + slot as u32)?.1;
        }
        self.telephony.receiver = Some(ReceiverPublic {
            scope,
            public: key.public,
            sealed_private: key.sealed,
            writer: self
                .vault
                .as_mut()
                .ok_or(AppError::Locked)?
                .receipt_writer(&scope)?,
            objects,
        });
        Ok(())
    }
    pub fn revoke_sealed_reception(&mut self) {
        self.telephony.receiver = None;
    }
    /// Supervisor-only, outside SVC. A successful durable return permits the
    /// trusted modem owner to ACK; any failure leaves the modem receipt intact.
    pub fn save_sealed_received_sms(
        &mut self,
        received: IncomingSms<'_>,
    ) -> Result<SealedReceipt, AppError> {
        self.checkpoint()?;
        if received.subscription == 0
            || received.stable_sim == [0; 32]
            || received.modem_identity == [0; 32]
            || received.tpdu.is_empty()
            || received.tpdu.len() > MAX_TPDU
        {
            return Err(AppError::Invalid);
        }
        let receiver = self.telephony.receiver.as_ref().ok_or(AppError::Locked)?;
        let slot = receiver
            .objects
            .iter()
            .position(|id| !self.store.contains(*id))
            .ok_or(AppError::Capacity)?;
        let id = receiver.objects[slot];
        let mut record = JournalRecord {
            id: JournalId {
                scope: receiver.scope,
                value: 1,
            },
            owner: AppId([0; 32]),
            intent: None,
            notification_pending: false,
            timestamp_kind: TimestampKind::Monotonic,
            dedup: [0; 16],
            kind: Kind::IncomingSms,
            state: State::Received,
            subscription: received.subscription,
            at: received.at,
            stable_sim: received.stable_sim,
            modem_identity: received.modem_identity,
            number: Text::EMPTY,
            text: Zeroizing::new(alloc::string::String::new()),
            tpdu: Zeroizing::new(Vec::new()),
        };
        record.number = Text::new(received.origin)?;
        record.text = message_text(received.text)?;
        record.tpdu = Zeroizing::new(received.tpdu.to_vec());
        let envelope = receiver.writer.seal(
            &receiver.public,
            &receiver.scope,
            &id.0,
            &encode_record(&record)?,
        )?;
        self.checkpoint()?;
        let mut plan = WritePlan::new();
        plan.reserve(id, envelope.len()).map_err(storage)?;
        let result = (|| {
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            tx.put(id, &envelope).map_err(storage)?;
            tx.commit().map_err(storage)
        })();
        if result == Err(AppError::Storage) {
            self.invalidate_private_state();
        }
        result?;
        Ok(SealedReceipt { slot: slot as u8 })
    }
    /// Import at most one capsule after unlock. Commit journal first, then
    /// retire the capsule: interruption between these commits is deduplicated.
    pub fn import_sealed_receipt(&mut self) -> Result<Option<JournalId>, AppError> {
        let (scope, _) = self.journal_scope()?;
        let receiver = self
            .telephony
            .receiver
            .as_ref()
            .filter(|r| r.scope == scope)
            .ok_or(AppError::Busy)?;
        let Some(id) = receiver
            .objects
            .iter()
            .copied()
            .find(|id| self.store.contains(*id))
        else {
            return Ok(None);
        };
        let saved = self.store.read(id).map_err(storage)?;
        let clear = self.vault.as_mut().ok_or(AppError::Locked)?.open_receipt(
            &scope,
            &id.0,
            &receiver.sealed_private,
            &saved.bytes,
        )?;
        let record = decode_record(scope, &clear)?;
        if record.kind != Kind::IncomingSms
            || record.state != State::Received
            || record.intent.is_some()
            || record.owner != AppId([0; 32])
        {
            return Err(AppError::Invalid);
        }
        let journal = self.save_received_sms(IncomingSms {
            subscription: record.subscription,
            stable_sim: record.stable_sim,
            modem_identity: record.modem_identity,
            tpdu: &record.tpdu,
            origin: record.number.as_str(),
            text: &record.text,
            at: record.at,
        })?;
        self.checkpoint()?;
        let result = (|| {
            let mut tx = self
                .store
                .begin_bounded(WritePlan::new())
                .map_err(storage)?;
            tx.remove(id);
            tx.commit().map_err(storage)
        })();
        if result == Err(AppError::Storage) {
            self.invalidate_private_state();
        }
        result?;
        Ok(Some(journal))
    }
    /// Explicit bounded logical-format migration. All v1 pages are verified
    /// before publishing v2 atomically; OGST and the vault are not converted.
    pub fn migrate_communication_journal(&mut self) -> Result<bool, AppError> {
        if self.journal_dynamic_mode()? {
            return Ok(false);
        }

        let (scope, id) = self.journal_scope()?;
        let mut index = self.journal_index(scope, id)?;
        if index.legacy.is_none() {
            return Ok(false);
        }
        let revision = self
            .store
            .generation()
            .checked_add(1)
            .ok_or(AppError::Capacity)?;
        let mut staged = Vec::with_capacity(LEGACY_PAGES);
        for slot in 0..LEGACY_PAGES {
            if index.pages[slot].revision == 0 {
                continue;
            }
            self.checkpoint()?;
            let old = self.journal_page(scope, &index, slot)?;
            let mut page = RecordPage::empty(revision).map_err(storage)?;
            let mut notices = 0;
            let mut filter = 0;
            for (position, (key, bytes)) in old.iter().enumerate() {
                let mut record = decode_record(scope, bytes)?;
                record.dedup.copy_from_slice(
                    &index.legacy.as_ref().ok_or(AppError::Invalid)?[record.id.value as usize - 1]
                        [..16],
                );
                // Old rows may already have produced a notification. Preserve
                // their old semantics rather than re-notifying every history.
                record.notification_pending = false;
                page.put(key, &encode_record(&record)?).map_err(storage)?;
                if record.notification_pending {
                    notices |= 1 << position;
                }
                if record.dedup != [0; 16] {
                    filter |= dedup_filter(&record.dedup);
                }
            }
            let (_, page_id) = self.private_scope(OWNER, slot as u32 + 1)?;
            let cipher = self
                .vault
                .as_mut()
                .ok_or(AppError::Locked)?
                .encrypt_scoped(&scope, &page_id.0, revision, page.as_bytes())?;
            index.pages[slot].revision = revision;
            index.pages[slot].notices = notices;
            index.pages[slot].dedup_filter = filter;
            staged.push((page_id, cipher));
        }
        index.legacy = None;
        index.revision = index.revision.checked_add(1).ok_or(AppError::Capacity)?;
        let cipher = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .encrypt_scoped(&scope, &id.0, revision, &index.encode())?;
        self.checkpoint()?;
        let mut plan = WritePlan::new();
        plan.reserve(id, cipher.len()).map_err(storage)?;
        for (id, bytes) in &staged {
            plan.reserve(*id, bytes.len()).map_err(storage)?;
        }
        let result = (|| {
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            for (id, bytes) in &staged {
                tx.put(*id, bytes).map_err(storage)?;
            }
            tx.put(id, &cipher).map_err(storage)?;
            tx.commit().map_err(storage)
        })();
        if result == Err(AppError::Storage) {
            self.invalidate_private_state();
        }
        result?;
        self.telephony.cache = None;
        Ok(true)
    }
    /// Durable notification outbox. Return the oldest pending fact; delivery
    /// must be idempotent by JournalId and ACK follows the centre's commit.
    pub fn pending_communication_notification(&mut self) -> Result<Option<JournalId>, AppError> {
        if self.journal_dynamic_mode()? {
            return self.dynamic_pending_notice();
        }

        let (scope, id) = self.journal_scope()?;
        let index = self.journal_index(scope, id)?;
        let Some((slot, meta)) = index
            .pages
            .iter()
            .enumerate()
            .filter(|(_, p)| p.notices != 0)
            .min_by_key(|(_, p)| p.first)
        else {
            return Ok(None);
        };
        let page = self.journal_page(scope, &index, slot)?;
        for (_, bytes) in page.iter() {
            let record = decode_record(scope, bytes)?;
            if record.notification_pending {
                return Ok(Some(record.id));
            }
        }
        let _ = meta;
        Err(AppError::Invalid)
    }
    pub fn ack_communication_notification(&mut self, record_id: JournalId) -> Result<(), AppError> {
        if self.journal_dynamic_mode()? {
            return self.dynamic_ack_notice(record_id);
        }

        let (scope, id) = self.journal_scope()?;
        if scope != record_id.scope {
            return Err(AppError::StaleInstance);
        }
        let mut index = self.journal_index(scope, id)?;
        let slot = index.locate(record_id.value)?;
        let mut page = self.journal_page(scope, &index, slot)?;
        let mut record = decode_record(
            scope,
            page.get(key(record_id.value)).ok_or(AppError::NotFound)?,
        )?;
        if !record.notification_pending {
            return Ok(());
        }
        record.notification_pending = false;
        page.put(key(record_id.value), &encode_record(&record)?)
            .map_err(storage)?;
        self.commit_journal(scope, id, &mut index, slot, &page)
    }
    /// Archive a page only after every outcome is terminal and all notices
    /// have been durably acknowledged. Archived rows remain readable by ID.
    pub fn archive_communication_page(&mut self, anchor: JournalId) -> Result<(), AppError> {
        if self.journal_dynamic_mode()? {
            let (_, record) = self.dynamic_record(anchor)?;
            return if record.state.terminal() && !record.notification_pending {
                Ok(())
            } else {
                Err(AppError::Busy)
            };
        }

        let (scope, id) = self.journal_scope()?;
        if scope != anchor.scope {
            return Err(AppError::StaleInstance);
        }
        let mut index = self.journal_index(scope, id)?;
        let slot = index.locate(anchor.value)?;
        let page = self.journal_page(scope, &index, slot)?;
        for (_, bytes) in page.iter() {
            let record = decode_record(scope, bytes)?;
            if !record.state.terminal() || record.notification_pending {
                return Err(AppError::Busy);
            }
        }
        if index.pages[slot].archived {
            return Ok(());
        }
        index.pages[slot].archived = true;
        self.commit_journal(scope, id, &mut index, slot, &page)
    }
    /// Prepare the bounded private query cache outside SVC/IRQ/rendering.
    /// Each page is verified separately with a cancellation checkpoint before
    /// and after it; the cache becomes visible only after complete validation.
    pub fn warm_telephony_requests(&mut self) -> Result<(), AppError> {
        self.key()?;
        let data_scope = self.data_scope().ok_or(AppError::Locked)?;
        if self
            .telephony
            .cache
            .as_ref()
            .is_some_and(|cache| cache.scope == data_scope)
        {
            return Ok(());
        }
        self.telephony.cache = None;
        let (scope, index_id) = self.journal_scope()?;
        if self.journal_dynamic_mode()? {
            return self.warm_dynamic_requests(data_scope);
        }
        let index = self.journal_index(scope, index_id)?;
        let mut cache = PendingCache {
            scope: data_scope,
            current_format: index.legacy.is_none(),
            dynamic: false,
            negatives: Vec::new(),
            entries: Vec::with_capacity(LEGACY_CAPACITY),
            intents: Vec::with_capacity(CAPACITY),
        };
        for page_number in 0..PAGE_COUNT {
            if index.pages[page_number].revision == 0 {
                continue;
            }
            self.checkpoint()?;
            let page = self.journal_page(scope, &index, page_number)?;
            for (_, bytes) in page.iter() {
                let mut record = decode_record(scope, bytes)?;
                // A warmed cache after reboot/lock carries historical facts,
                // never an assertion that the old modem operation is live.
                record.state = record.state.historical();
                cache.update(&record)?;
            }
            self.checkpoint()?;
        }
        self.telephony.cache = Some(cache);
        Ok(())
    }
    fn update_telephony_cache(&mut self, record: &JournalRecord) {
        let scope = self.data_scope();
        if let Some(cache) = self.telephony.cache.as_mut()
            && (Some(cache.scope) != scope || cache.update(record).is_err())
        {
            self.telephony.cache = None;
        }
    }
    fn find_journal_dedup(
        &mut self,
        scope: [u8; 32],
        index: &Index,
        dedup: [u8; 32],
    ) -> Result<Option<u64>, AppError> {
        if self.journal_dynamic_mode()? {
            return self.dynamic_dedup(dedup);
        }

        if dedup == [0; 32] {
            return Ok(None);
        }
        if let Some(keys) = &index.legacy {
            return Ok(keys.iter().position(|v| *v == dedup).map(|n| n as u64 + 1));
        }
        for slot in 0..PAGE_COUNT {
            if index.pages[slot].revision == 0
                || index.pages[slot].dedup_filter & dedup_filter(&dedup[..16])
                    != dedup_filter(&dedup[..16])
            {
                continue;
            }
            self.checkpoint()?;
            let page = self.journal_page(scope, index, slot)?;
            for (_, bytes) in page.iter() {
                let record = decode_record(scope, bytes)?;
                if record.dedup == dedup[..16] {
                    return Ok(Some(record.id.value));
                }
            }
        }
        Ok(None)
    }
    pub(super) fn communication_scope_id(&mut self) -> Result<[u8; 32], AppError> {
        self.journal_scope().map(|(scope, _)| scope)
    }
    pub fn resolve_communication_record(&mut self, value: u64) -> Result<JournalRecord, AppError> {
        let scope = self.communication_scope_id()?;
        self.read_communication_record(JournalId { scope, value })
    }
    fn journal_scope(&mut self) -> Result<([u8; 32], ObjectId), AppError> {
        self.checkpoint()?;
        let scope = self.private_scope(OWNER, 0)?;
        if self.temporary_data() {
            return Err(AppError::Denied);
        }
        Ok(scope)
    }
    fn journal_index(&mut self, scope: [u8; 32], id: ObjectId) -> Result<Index, AppError> {
        if self.journal_dynamic_mode()? {
            let meta = self.dynamic_meta()?;
            return Ok(Index {
                next: meta.next,
                revision: meta.revision,
                pages: Box::new([PageMeta::default(); PAGE_COUNT]),
                legacy: None,
            });
        }

        match self.store.read(id).map_err(storage) {
            Ok(record) => Index::decode(
                &self
                    .vault
                    .as_mut()
                    .ok_or(AppError::Locked)?
                    .decrypt_scoped(&scope, &id.0, record.revision, &record.bytes)?,
            ),
            Err(AppError::NotFound) => {
                // Existing pages without their authenticated index are damaged
                // state, never an empty journal which may be silently reset.
                for page in 0..PAGE_COUNT {
                    let (_, page_id) = self.private_scope(OWNER, page as u32 + 1)?;
                    if self.store.contains(page_id) {
                        return Err(AppError::Storage);
                    }
                }
                Ok(Index::default())
            }
            Err(error) => Err(error),
        }
    }
    fn journal_page(
        &mut self,
        scope: [u8; 32],
        index: &Index,
        page: usize,
    ) -> Result<RecordPage, AppError> {
        let (_, id) = self.private_scope(OWNER, page as u32 + 1)?;
        if index.pages[page].revision == 0 {
            return RecordPage::empty(index.revision.checked_add(1).ok_or(AppError::Capacity)?)
                .map_err(storage);
        }
        let saved = self.store.read(id).map_err(storage)?;
        if saved.revision != index.pages[page].revision {
            return Err(AppError::Authentication);
        }
        let clear = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .decrypt_scoped(&scope, &id.0, saved.revision, &saved.bytes)?;
        let decoded = RecordPage::decode(&clear).map_err(storage)?;
        let first = index.pages[page].first;
        let count = (index.pages[page].last - first + 1) as usize;
        if decoded.len() != count {
            return Err(AppError::Invalid);
        }
        let mut notices = 0u8;
        let mut filter = 0u64;
        for (offset, (key, bytes)) in decoded.iter().enumerate() {
            let expected = first + offset as u64;
            let record = decode_record(scope, bytes)?;
            if key != self::key(expected) || record.id.value != expected {
                return Err(AppError::Invalid);
            }
            if record.notification_pending {
                notices |= 1 << offset;
            }
            if record.dedup != [0; 16] {
                filter |= dedup_filter(&record.dedup);
            }
        }
        if index.legacy.is_none()
            && (notices != index.pages[page].notices || filter != index.pages[page].dedup_filter)
        {
            return Err(AppError::Authentication);
        }
        Ok(decoded)
    }
    fn commit_journal(
        &mut self,
        scope: [u8; 32],
        index_id: ObjectId,
        index: &mut Index,
        page_number: usize,
        page: &RecordPage,
    ) -> Result<(), AppError> {
        let revision = self
            .store
            .generation()
            .checked_add(1)
            .ok_or(AppError::Capacity)?;
        index.revision = index.revision.checked_add(1).ok_or(AppError::Capacity)?;
        if index.legacy.is_some() {
            return Err(AppError::Unsupported);
        }
        let meta = &mut index.pages[page_number];
        meta.revision = revision;
        meta.notices = 0;
        meta.dedup_filter = 0;
        for (offset, (_, bytes)) in page.iter().enumerate() {
            let record = decode_record(scope, bytes)?;
            if offset == 0 {
                meta.first = record.id.value;
            }
            meta.last = record.id.value;
            if record.notification_pending {
                meta.notices |= 1 << offset;
            }
            if record.dedup != [0; 16] {
                meta.dedup_filter |= dedup_filter(&record.dedup);
            }
        }
        let (_, page_id) = self.private_scope(OWNER, page_number as u32 + 1)?;
        let clear = index.encode();
        let vault = self.vault.as_mut().ok_or(AppError::Locked)?;
        let index_cipher = vault.encrypt_scoped(&scope, &index_id.0, revision, &clear)?;
        let page_cipher = vault.encrypt_scoped(&scope, &page_id.0, revision, page.as_bytes())?;
        self.checkpoint()?;
        let mut plan = WritePlan::new();
        plan.reserve(index_id, index_cipher.len())
            .map_err(storage)?;
        plan.reserve(page_id, page_cipher.len()).map_err(storage)?;
        let result = (|| {
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            if tx.revision() != revision {
                return Err(AppError::StaleInstance);
            }
            tx.put(page_id, &page_cipher).map_err(storage)?;
            tx.put(index_id, &index_cipher).map_err(storage)?;
            tx.commit().map_err(storage)
        })();
        if result == Err(AppError::Storage) {
            self.invalidate_private_state();
        }
        result
    }
    fn append_journal(
        &mut self,
        mut record: JournalRecord,
        dedup: [u8; 32],
    ) -> Result<JournalId, AppError> {
        if self.journal_dynamic_mode()? {
            return self.dynamic_append(record, dedup);
        }

        let (scope, id) = self.journal_scope()?;
        let mut index = self.journal_index(scope, id)?;
        if let Some(value) = self.find_journal_dedup(scope, &index, dedup)? {
            return Ok(JournalId { scope, value });
        }
        let value = index.next;
        let page_number = index.append_slot()?;
        let mut page = self.journal_page(scope, &index, page_number)?;
        record.id = JournalId { scope, value };
        record.dedup.copy_from_slice(&dedup[..16]);
        record.notification_pending = notice_state(record.kind, record.state);
        page.put(key(value), &encode_record(&record)?)
            .map_err(storage)?;
        index.next = value
            .checked_add(1)
            .filter(|v| *v < u64::MAX)
            .ok_or(AppError::Capacity)?;
        self.commit_journal(scope, id, &mut index, page_number, &page)?;
        self.update_telephony_cache(&record);
        Ok(record.id)
    }
    pub fn save_outgoing_intent_identified(
        &mut self,
        owner: AppId,
        intent: IntentId,
        request: &Request,
        context: OutgoingContext,
    ) -> Result<SaveIntent, AppError> {
        self.journal_scope()?;
        request.validate()?;
        if owner == AppId([0; 32])
            || context.subscription == 0
            || context.stable_sim == [0; 32]
            || context.modem_identity == [0; 32]
        {
            return Err(AppError::Invalid);
        }
        let mut material = Zeroizing::new(Vec::with_capacity(80));
        material.extend_from_slice(b"ogen.intent.v1");
        material.extend_from_slice(&owner.0);
        material.extend_from_slice(&intent.to_bytes());
        let dedup = gen_crypto::digest(&material);
        let (scope, index_id) = self.journal_scope()?;
        let dynamic = self.journal_dynamic_mode()?;
        if dynamic && let Some(saved) = self.dynamic_existing_intent(owner, intent, request)? {
            self.telephony.committed_intent(
                owner,
                self.data_scope().ok_or(AppError::Locked)?,
                intent,
            );
            return Ok(saved);
        }
        let index = self.journal_index(scope, index_id)?;
        if !dynamic && let Some(value) = self.find_journal_dedup(scope, &index, dedup)? {
            let record = self.read_communication_record(JournalId { scope, value })?;
            let same = match request {
                Request::Dial { number } => {
                    record.kind == Kind::OutgoingCall && record.number == *number
                }
                Request::Sms { number, text } => {
                    record.kind == Kind::OutgoingSms
                        && record.number == *number
                        && record.text.as_str() == text.as_str()
                }
            };
            if record.owner != owner || record.intent != Some(intent) || !same {
                return Err(AppError::Invalid);
            }
            self.telephony.committed_intent(
                owner,
                self.data_scope().ok_or(AppError::Locked)?,
                intent,
            );
            return Ok(SaveIntent {
                id: record.id,
                created: false,
                state: record.state,
            });
        }
        let (kind, number, text) = match request {
            Request::Dial { number } => (Kind::OutgoingCall, *number, message_text("")?),
            Request::Sms { number, text } => {
                (Kind::OutgoingSms, *number, message_text(text.as_str())?)
            }
        };
        let record = JournalRecord {
            id: JournalId { scope, value: 0 },
            owner,
            intent: Some(intent),
            notification_pending: false,
            timestamp_kind: TimestampKind::Monotonic,
            dedup: [0; 16],
            kind,
            state: State::Intent,
            subscription: context.subscription,
            at: context.at,
            stable_sim: context.stable_sim,
            modem_identity: context.modem_identity,
            number,
            text,
            tpdu: Zeroizing::new(Vec::new()),
        };
        let id = self.append_journal(record, dedup)?;
        self.telephony
            .committed_intent(owner, self.data_scope().ok_or(AppError::Locked)?, intent);
        Ok(SaveIntent {
            id,
            created: true,
            state: State::Intent,
        })
    }
    /// Durable intent only. The service must record InFlight before a backend
    /// submission; no code in this module replays saved intents automatically.
    pub fn save_outgoing_intent(
        &mut self,
        owner: AppId,
        request: &Request,
    ) -> Result<JournalId, AppError> {
        self.save_outgoing_in_context(
            owner,
            request,
            OutgoingContext {
                subscription: 0,
                stable_sim: [0; 32],
                modem_identity: [0; 32],
                at: self.last_time,
            },
        )
    }
    /// Persist the selected subscription provenance in the same transaction
    /// as the intent, before any modem I/O may begin.
    pub fn save_outgoing_intent_for(
        &mut self,
        owner: AppId,
        request: &Request,
        context: OutgoingContext,
    ) -> Result<JournalId, AppError> {
        if context.subscription == 0
            || context.stable_sim == [0; 32]
            || context.modem_identity == [0; 32]
        {
            return Err(AppError::Invalid);
        }
        self.save_outgoing_in_context(owner, request, context)
    }
    fn save_outgoing_in_context(
        &mut self,
        owner: AppId,
        request: &Request,
        context: OutgoingContext,
    ) -> Result<JournalId, AppError> {
        self.journal_scope()?;
        request.validate()?;
        if owner == AppId([0; 32]) {
            return Err(AppError::Denied);
        }
        let (kind, number, text) = match request {
            Request::Dial { number } => (Kind::OutgoingCall, *number, message_text("")?),
            Request::Sms { number, text } => {
                (Kind::OutgoingSms, *number, message_text(text.as_str())?)
            }
        };
        let record = JournalRecord {
            intent: None,
            notification_pending: false,
            timestamp_kind: TimestampKind::Monotonic,
            dedup: [0; 16],
            owner,
            id: JournalId {
                scope: [0; 32],
                value: 0,
            },
            kind,
            state: State::Intent,
            subscription: context.subscription,
            at: context.at,
            stable_sim: context.stable_sim,
            modem_identity: context.modem_identity,
            number,
            text,
            tpdu: Zeroizing::new(Vec::new()),
        };
        let id = self.append_journal(record, [0; 32])?;
        if let Some(scope) = self.data_scope() {
            self.telephony.committed(owner, scope, request);
        }
        Ok(id)
    }
    pub fn update_communication_status(
        &mut self,
        record_id: JournalId,
        state: State,
    ) -> Result<(), AppError> {
        if self.journal_dynamic_mode()? {
            let (_, mut record) = self.dynamic_record(record_id)?;
            if record.state == state {
                return Ok(());
            }
            if !valid_state(record.kind, state) || !record.state.may_advance_to(state) {
                return Err(AppError::Invalid);
            }
            record.state = state;
            record.notification_pending |= notice_state(record.kind, state);
            return self.dynamic_update_record(&record);
        }

        let (scope, id) = self.journal_scope()?;
        if scope != record_id.scope {
            return Err(AppError::StaleInstance);
        }
        let mut index = self.journal_index(scope, id)?;
        if record_id.value >= index.next {
            return Err(AppError::NotFound);
        }
        let page_number = index.locate(record_id.value)?;
        let mut page = self.journal_page(scope, &index, page_number)?;
        let mut record = decode_record(
            scope,
            page.get(key(record_id.value)).ok_or(AppError::NotFound)?,
        )?;
        if record.state == state {
            return Ok(());
        }
        if !valid_state(record.kind, state) || !record.state.may_advance_to(state) {
            return Err(AppError::Invalid);
        }
        record.state = state;
        record.notification_pending |= notice_state(record.kind, state);
        page.put(key(record_id.value), &encode_record(&record)?)
            .map_err(storage)?;
        self.commit_journal(scope, id, &mut index, page_number, &page)?;
        self.update_telephony_cache(&record);
        Ok(())
    }
    /// Persists one delivered fragment before the caller acknowledges its
    /// modem receipt. Locked/temporary scopes refuse the write: keep the modem
    /// message pending. Retries after a crash return the same durable identity.
    pub fn save_received_sms(&mut self, received: IncomingSms<'_>) -> Result<JournalId, AppError> {
        self.journal_scope()?;
        if received.subscription == 0
            || received.stable_sim == [0; 32]
            || received.tpdu.is_empty()
            || received.tpdu.len() > MAX_TPDU
        {
            return Err(AppError::Invalid);
        }
        let mut material = Zeroizing::new(Vec::with_capacity(64 + MAX_TPDU));
        material.extend_from_slice(b"ogen.sms.received.v1\0");
        material.extend_from_slice(&received.stable_sim);
        material.extend_from_slice(received.tpdu);
        let dedup = gen_crypto::digest(&material);
        let mut record = JournalRecord {
            intent: None,
            notification_pending: false,
            timestamp_kind: TimestampKind::Monotonic,
            dedup: [0; 16],
            owner: AppId([0; 32]),
            id: JournalId {
                scope: [0; 32],
                value: 0,
            },
            kind: Kind::IncomingSms,
            state: State::Received,
            subscription: received.subscription,
            at: received.at,
            stable_sim: received.stable_sim,
            modem_identity: received.modem_identity,
            number: Text::EMPTY,
            text: Zeroizing::new(alloc::string::String::new()),
            tpdu: Zeroizing::new(Vec::new()),
        };
        record.number = Text::new(received.origin)?;
        record.text = message_text(received.text)?;
        record.tpdu = Zeroizing::new(received.tpdu.to_vec());
        self.append_journal(record, dedup)
    }
    /// Allocate one incoming call under the current authenticated scope. The
    /// owner retains the returned id with the live call and uses status updates
    /// thereafter. No modem epoch/slot is invented as a persistent identity.
    /// An ambiguous storage error must not be retried as a fresh append.
    pub fn save_incoming_call(
        &mut self,
        context: OutgoingContext,
        state: State,
    ) -> Result<JournalId, AppError> {
        self.journal_scope()?;
        if context.subscription == 0
            || context.stable_sim == [0; 32]
            || context.modem_identity == [0; 32]
            || !matches!(
                state,
                State::Ringing | State::Active | State::Ended | State::Missed | State::Unknown
            )
        {
            return Err(AppError::Invalid);
        }
        self.append_journal(
            JournalRecord {
                intent: None,
                notification_pending: false,
                timestamp_kind: TimestampKind::Monotonic,
                dedup: [0; 16],
                owner: AppId([0; 32]),
                id: JournalId {
                    scope: [0; 32],
                    value: 0,
                },
                kind: Kind::IncomingCall,
                state,
                subscription: context.subscription,
                at: context.at,
                stable_sim: context.stable_sim,
                modem_identity: context.modem_identity,
                // Public call events do not include a caller number. Keep this
                // genuinely absent instead of manufacturing a contact or identity.
                number: Text::EMPTY,
                text: Zeroizing::new(alloc::string::String::new()),
                tpdu: Zeroizing::new(Vec::new()),
            },
            [0; 32],
        )
    }
    pub fn save_call_event(&mut self, event: CallEvent<'_>) -> Result<JournalId, AppError> {
        if event.subscription == 0
            || event.event_identity == [0; 32]
            || !valid_state(Kind::IncomingCall, event.state)
        {
            return Err(AppError::Invalid);
        }
        let (scope, id) = self.journal_scope()?;
        let index = self.journal_index(scope, id)?;
        let mut material = Zeroizing::new(Vec::with_capacity(64));
        material.extend_from_slice(b"ogen.call.received.v1\0");
        material.extend_from_slice(&event.event_identity);
        material.extend_from_slice(&event.subscription.to_le_bytes());
        let dedup = gen_crypto::digest(&material);
        if let Some(value) = self.find_journal_dedup(scope, &index, dedup)? {
            let id = JournalId { scope, value };
            self.update_communication_status(id, event.state)?;
            return Ok(id);
        }
        let record = JournalRecord {
            intent: None,
            notification_pending: false,
            timestamp_kind: TimestampKind::Monotonic,
            dedup: [0; 16],
            owner: AppId([0; 32]),
            id: JournalId { scope, value: 0 },
            kind: Kind::IncomingCall,
            state: event.state,
            subscription: event.subscription,
            at: event.at,
            stable_sim: [0; 32],
            modem_identity: [0; 32],
            number: Text::new(event.number)?,
            text: Zeroizing::new(alloc::string::String::new()),
            tpdu: Zeroizing::new(Vec::new()),
        };
        self.append_journal(record, dedup)
    }
    /// One record from its authenticated page; an encoded id is not authority.
    pub fn read_communication_record(
        &mut self,
        record_id: JournalId,
    ) -> Result<JournalRecord, AppError> {
        if self.journal_dynamic_mode()? {
            let (_, mut record) = self.dynamic_record(record_id)?;
            record.state = record.state.historical();
            return Ok(record);
        }

        let (scope, id) = self.journal_scope()?;
        if scope != record_id.scope {
            return Err(AppError::StaleInstance);
        }
        let index = self.journal_index(scope, id)?;
        if record_id.value >= index.next {
            return Err(AppError::NotFound);
        }
        let page = self.journal_page(scope, &index, index.locate(record_id.value)?)?;
        let mut record = decode_record(
            scope,
            page.get(key(record_id.value)).ok_or(AppError::Invalid)?,
        )?;
        record.state = record.state.historical();
        self.checkpoint()?;
        Ok(record)
    }
    /// Reverse chronological, one physical page per call. Cursor scope and
    /// journal revision are authenticated; updates invalidate old cursors.
    pub fn read_communication_page(
        &mut self,
        cursor: Option<Cursor>,
    ) -> Result<JournalPage, AppError> {
        if self.journal_dynamic_mode()? {
            return self.dynamic_page(cursor);
        }

        let (scope, id) = self.journal_scope()?;
        let index = self.journal_index(scope, id)?;
        let before = if let Some(cursor) = cursor {
            if cursor.scope != scope
                || cursor.revision != index.revision
                || cursor.before == 0
                || cursor.before > index.next
            {
                return Err(AppError::StaleInstance);
            }
            cursor.before
        } else {
            index.next
        };
        let mut out = JournalPage {
            records: Vec::with_capacity(PAGE_RECORDS),
            next: None,
            revision: index.revision,
        };
        if before == 1 {
            return Ok(out);
        }
        let Some(page_number) = index.older(before) else {
            return Ok(out);
        };
        let page = self.journal_page(scope, &index, page_number)?;
        let first = index.pages[page_number].first;
        let last = index.pages[page_number].last.min(before - 1);
        for value in (first..=last).rev() {
            let mut record = decode_record(scope, page.get(key(value)).ok_or(AppError::Invalid)?)?;
            record.state = record.state.historical();
            out.records.push(record);
        }
        if index.older(first).is_some() {
            out.next = Some(Cursor {
                scope,
                revision: index.revision,
                before: first,
            });
        }
        self.checkpoint()?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn statuses_never_reopen_terminal_or_uncertain_operations_and_identifiers_are_strict() {
        for state in [
            State::Delivered,
            State::Failed,
            State::Ended,
            State::Missed,
            State::Received,
        ] {
            assert!(!state.may_advance_to(State::Intent));
            assert!(!state.may_advance_to(State::InFlight));
        }
        assert!(!State::Unknown.may_advance_to(State::InFlight));
        assert!(!State::Submitted.may_advance_to(State::InFlight));
        assert!(State::Unknown.may_advance_to(State::Delivered));
        let id = JournalId {
            scope: [4; 32],
            value: CAPACITY as u64,
        };
        assert_eq!(JournalId::from_bytes(&id.to_bytes()), Ok(id));
        assert!(JournalId::from_bytes(&[0; 40]).is_err());
        let cursor = Cursor {
            scope: [4; 32],
            revision: 8,
            before: 9,
        };
        assert_eq!(Cursor::from_bytes(&cursor.to_bytes()), Ok(cursor));
        for length in 0..48 {
            assert!(Cursor::from_bytes(&cursor.to_bytes()[..length]).is_err());
        }
        let mut malformed = cursor.to_bytes();
        malformed[40..].copy_from_slice(&0u64.to_le_bytes());
        assert!(Cursor::from_bytes(&malformed).is_err());
    }
    #[test]
    fn eight_maximum_records_fit_one_page_and_all_truncations_fail() {
        let mut record = JournalRecord {
            intent: None,
            notification_pending: false,
            timestamp_kind: TimestampKind::Monotonic,
            dedup: [0; 16],
            owner: AppId([0; 32]),
            id: JournalId {
                scope: [3; 32],
                value: 1,
            },
            kind: Kind::IncomingSms,
            state: State::Received,
            subscription: 1,
            at: 1,
            stable_sim: [2; 32],
            modem_identity: [4; 32],
            number: Text::new(&"n".repeat(64)).unwrap(),
            text: message_text(&"x".repeat(MAX_TEXT)).unwrap(),
            tpdu: Zeroizing::new(alloc::vec![7;MAX_TPDU]),
        };
        let encoded = encode_record(&record).unwrap();
        assert_eq!(encoded.len(), MAX_RECORD_WIRE);
        for end in 0..encoded.len() {
            assert!(
                decode_record([3; 32], &encoded[..end]).is_err(),
                "truncation {end}"
            );
        }
        assert_eq!(
            decode_record([3; 32], &encoded).unwrap().tpdu.len(),
            MAX_TPDU
        );
        let mut page = RecordPage::empty(1).unwrap();
        for id in 1..=PAGE_RECORDS as u64 {
            record.id.value = id;
            page.put(key(id), &encode_record(&record).unwrap()).unwrap();
        }
        assert!(page.put(key(9), &encoded).is_err());
        assert_eq!(page.len(), PAGE_RECORDS);
    }
    #[test]
    fn paged_index_rejects_overlap_but_accepts_ids_independent_of_physical_slots() {
        let mut index = Index::default();
        index.revision = 1;
        index.next = 9001;
        index.pages[0] = PageMeta {
            revision: 2,
            first: 8993,
            last: 9000,
            ..PageMeta::default()
        };
        index.pages[17] = PageMeta {
            revision: 1,
            first: 129,
            last: 136,
            archived: true,
            ..PageMeta::default()
        };
        let decoded = Index::decode(&index.encode()).unwrap();
        assert_eq!(decoded.locate(129), Ok(17));
        assert_eq!(decoded.locate(9000), Ok(0));
        assert_eq!(decoded.older(9001), Some(0));
        assert_eq!(decoded.older(8993), Some(17));
        assert_eq!(decoded.append_slot(), Ok(1));
        index.pages[1] = PageMeta {
            revision: 3,
            first: 130,
            last: 137,
            ..PageMeta::default()
        };
        assert!(Index::decode(&index.encode()).is_err());
    }
    #[test]
    fn legacy_index_decode_preserves_revision_ranges_and_full_dedup_keys() {
        let mut clear = Vec::new();
        clear.extend_from_slice(b"OGCJ\x01\0\0\0");
        clear.extend_from_slice(&3u64.to_le_bytes());
        clear.extend_from_slice(&10u64.to_le_bytes());
        for slot in 0..16 {
            clear.extend_from_slice(&(if slot < 2 { slot as u64 + 1 } else { 0 }).to_le_bytes());
        }
        for slot in 0..128 {
            clear.extend_from_slice(&if slot == 1 { [3; 32] } else { [0; 32] });
        }
        let index = Index::decode(&clear).unwrap();
        assert_eq!(index.pages[1].first, 9);
        assert_eq!(index.pages[1].last, 9);
        assert_eq!(index.legacy.as_ref().unwrap()[1], [3; 32]);
        clear[16..24].copy_from_slice(&130u64.to_le_bytes());
        assert!(Index::decode(&clear).is_err());
    }
    #[derive(Clone)]
    struct MigrationDisk {
        blocks: Vec<[u8; 512]>,
        remaining: alloc::rc::Rc<core::cell::Cell<Option<usize>>>,
    }
    impl BlockDevice for MigrationDisk {
        fn sector_count(&self) -> u64 {
            self.blocks.len() as u64
        }
        fn read_sector(
            &mut self,
            n: u64,
            out: &mut [u8; 512],
        ) -> Result<(), gen_hal::services::DeviceError> {
            *out = *self
                .blocks
                .get(n as usize)
                .ok_or(gen_hal::services::DeviceError::Bounds)?;
            Ok(())
        }
        fn write_sector(
            &mut self,
            n: u64,
            b: &[u8; 512],
        ) -> Result<(), gen_hal::services::DeviceError> {
            if let Some(v) = self.remaining.get() {
                if v == 0 {
                    return Err(gen_hal::services::DeviceError::Failed);
                }
                self.remaining.set(Some(v - 1));
            }
            *self
                .blocks
                .get_mut(n as usize)
                .ok_or(gen_hal::services::DeviceError::Bounds)? = *b;
            Ok(())
        }
        fn flush(&mut self) -> Result<(), gen_hal::services::DeviceError> {
            if self.remaining.get() == Some(0) {
                Err(gen_hal::services::DeviceError::Failed)
            } else {
                Ok(())
            }
        }
    }
    #[test]
    fn legacy_migration_preserves_records_and_is_atomic_at_power_loss_boundaries() {
        let mut runtime = Runtime::format(MigrationDisk {
            blocks: alloc::vec![[0;512];8192],
            remaining: alloc::rc::Rc::new(core::cell::Cell::new(None)),
        })
        .unwrap();
        let mut manager = ApplicationManager::new();
        runtime
            .provision(&mut manager, &mut b"migration password".to_vec(), 0)
            .unwrap();
        let original = runtime
            .save_outgoing_intent(
                AppId::Messages,
                &Request::Sms {
                    number: Text::literal("123"),
                    text: Text::literal("legacy retained message"),
                },
            )
            .unwrap();
        let record = runtime.read_communication_record(original).unwrap();
        let v3 = encode_record(&record).unwrap();
        let mut v2 = Zeroizing::new(Vec::new());
        v2.extend_from_slice(b"OGCE\x02");
        v2.extend_from_slice(&v3[5..45]);
        v2.extend_from_slice(&v3[79..]);
        let (scope, index_id) = runtime.journal_scope().unwrap();
        let (_, page_id) = runtime.private_scope(OWNER, 1).unwrap();
        let revision = runtime.store.generation() + 1;
        let mut page = RecordPage::empty(revision).unwrap();
        page.put(key(1), &v2).unwrap();
        let mut index = Zeroizing::new(Vec::new());
        index.extend_from_slice(b"OGCJ\x01\0\0\0");
        index.extend_from_slice(&1u64.to_le_bytes());
        index.extend_from_slice(&2u64.to_le_bytes());
        for slot in 0..16 {
            index.extend_from_slice(&(if slot == 0 { revision } else { 0 }).to_le_bytes());
        }
        index.resize(LEGACY_INDEX_BYTES, 0);
        let vault = runtime.vault.as_mut().unwrap();
        let ic = vault
            .encrypt_scoped(&scope, &index_id.0, revision, &index)
            .unwrap();
        let pc = vault
            .encrypt_scoped(&scope, &page_id.0, revision, page.as_bytes())
            .unwrap();
        let mut plan = WritePlan::new();
        plan.reserve(index_id, ic.len()).unwrap();
        plan.reserve(page_id, pc.len()).unwrap();
        let mut tx = runtime.store.begin_bounded(plan).unwrap();
        tx.put(index_id, &ic).unwrap();
        tx.put(page_id, &pc).unwrap();
        tx.commit().unwrap();
        let baseline = runtime.into_device();
        for cut in [0, 35, 165, 300] {
            let mut runtime = Runtime::mount(baseline.clone()).unwrap();
            let mut manager = ApplicationManager::new();
            runtime
                .unlock(&mut manager, &mut b"migration password".to_vec(), 0)
                .unwrap();
            // Readers accept v1 without mutation. Writes require the explicit migration.
            assert_eq!(
                runtime
                    .read_communication_record(original)
                    .unwrap()
                    .text
                    .as_str(),
                "legacy retained message"
            );
            let disk = runtime.into_device();
            let fail = disk.remaining.clone();
            fail.set(None);
            let mut runtime = Runtime::mount(disk).unwrap();
            // Unlock writes anti-bruteforce metadata: inject only after authenticating.
            fail.set(None);
            runtime
                .unlock(&mut manager, &mut b"migration password".to_vec(), 0)
                .unwrap();
            fail.set(Some(cut));
            let outcome = runtime.migrate_communication_journal();
            let disk = runtime.into_device();
            fail.set(None);
            let mut runtime = Runtime::mount(disk).unwrap();
            let mut manager = ApplicationManager::new();
            runtime
                .unlock(&mut manager, &mut b"migration password".to_vec(), 0)
                .unwrap();
            let row = runtime.read_communication_record(original).unwrap();
            assert_eq!(row.text.as_str(), "legacy retained message");
            assert_eq!(row.id, original);
            let migrated = runtime.migrate_communication_journal().unwrap();
            if outcome.is_ok() {
                assert!(!migrated);
            }
            assert!(!runtime.migrate_communication_journal().unwrap());
            assert_eq!(runtime.pending_communication_notification().unwrap(), None);
            let fresh = runtime
                .save_outgoing_intent(
                    AppId::Messages,
                    &Request::Dial {
                        number: Text::literal("321"),
                    },
                )
                .unwrap();
            assert_eq!(fresh.value(), 2);
        }
    }
}
