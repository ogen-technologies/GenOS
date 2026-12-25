//! Private, bounded journal pages. Cursors are opaque to presentation code.
use super::{CallFilter, Route};
use crate::{AppError, Text};
use zeroize::Zeroize;
pub const HISTORY_ENTRIES: usize = 8;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoryFilter {
    Messages,
    Calls(CallFilter),
}
impl HistoryFilter {
    pub const fn route(self) -> Route {
        match self {
            Self::Messages => Route::Messages,
            Self::Calls(filter) => Route::Calls(super::CallsPage::History(filter)),
        }
    }
    pub const fn code(self) -> u64 {
        match self {
            Self::Messages => 1,
            Self::Calls(CallFilter::All) => 2,
            Self::Calls(CallFilter::Missed) => 3,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HistoryId {
    pub scope: [u8; 32],
    pub value: u64,
}
impl HistoryId {
    pub fn valid(self) -> bool {
        self.value != 0 && self.scope != [0; 32]
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HistoryCursor {
    payload: [u8; 48],
    filter: core::num::NonZeroU8,
}
impl HistoryCursor {
    /// Structural decoding grants no authority. The service still authenticates
    /// the journal scope/revision. The niche keeps Option<Cursor> bounded.
    pub fn from_service(bytes: [u8; 56]) -> Option<Self> {
        if !((1..=5).contains(&bytes[48])
            || bytes[48] & 15 == 6 && (1..=8).contains(&(bytes[48] >> 4)))
            || bytes[49..].iter().any(|byte| *byte != 0)
        {
            return None;
        }
        Some(Self {
            payload: bytes[..48].try_into().ok()?,
            filter: core::num::NonZeroU8::new(bytes[48])?,
        })
    }
    pub fn as_bytes(&self) -> [u8; 56] {
        let mut bytes = [0; 56];
        bytes[..48].copy_from_slice(&self.payload);
        bytes[48] = self.filter.get();
        bytes
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoryKind {
    OutgoingSms,
    IncomingSms,
    OutgoingMms,
    IncomingMms,
    OutgoingCall,
    IncomingCall,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoryState {
    PendingDownload,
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
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimestampKind {
    Unknown,
    Monotonic,
    Utc,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Continuation {
    pub part: u8,
    pub total: u8,
}
#[derive(Clone, Eq, PartialEq)]
pub struct HistoryEntry {
    pub id: HistoryId,
    pub kind: HistoryKind,
    pub state: HistoryState,
    pub at: u64,
    pub timestamp_kind: TimestampKind,
    pub subscription: u64,
    pub number: Text<64>,
    pub text: Text<512>,
    /// True only for an incoming multipart fragment not yet assembled.
    pub partial: bool,
    /// UTF-8 continuation of one fully assembled logical message, not a received fragment.
    pub continuation: Option<Continuation>,
}
impl core::fmt::Debug for HistoryEntry {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("HistoryEntry")
            .field("kind", &self.kind)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}
impl Drop for HistoryEntry {
    fn drop(&mut self) {
        self.number.clear();
        self.text.clear();
        self.id.scope.zeroize();
        self.id.value.zeroize();
        self.subscription.zeroize();
        self.at.zeroize();
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HistoryPage {
    pub filter: HistoryFilter,
    pub revision: u64,
    pub entries: [Option<HistoryEntry>; HISTORY_ENTRIES],
    pub next: Option<HistoryCursor>,
    pub error: Option<AppError>,
    pub detail: bool,
    /// Stable journal anchor, revalidated by the service for every continuation.
    pub conversation: Option<HistoryId>,
}
impl HistoryPage {
    pub const fn empty(filter: HistoryFilter) -> Self {
        Self {
            filter,
            revision: 0,
            entries: [const { None }; HISTORY_ENTRIES],
            next: None,
            error: None,
            detail: false,
            conversation: None,
        }
    }
    pub const fn failed(filter: HistoryFilter, error: AppError) -> Self {
        let mut page = Self::empty(filter);
        page.error = Some(error);
        page
    }
    pub fn valid(&self) -> bool {
        if self.conversation.is_some_and(|id| !id.valid())
            || self.conversation.is_some()
                && (self.filter != HistoryFilter::Messages || self.detail)
        {
            return false;
        }
        let scope = self
            .entries
            .iter()
            .flatten()
            .next()
            .map(|entry| entry.id.scope);
        for (i, entry) in self.entries.iter().enumerate() {
            if let Some(entry) = entry {
                if !entry.id.valid()
                    || Some(entry.id.scope) != scope
                    || self
                        .conversation
                        .is_some_and(|anchor| anchor.scope != entry.id.scope)
                    || self.entries[..i].iter().flatten().any(|previous| {
                        previous.id == entry.id
                            && match (previous.continuation, entry.continuation) {
                                (Some(a), Some(b)) => {
                                    a.total != b.total
                                        || a.part >= b.part
                                        || previous.subscription != entry.subscription
                                        || previous.at != entry.at
                                        || previous.timestamp_kind != entry.timestamp_kind
                                        || previous.state != entry.state
                                        || previous.number != entry.number
                                }
                                _ => true,
                            }
                    })
                {
                    return false;
                }
                let matches = match self.filter {
                    HistoryFilter::Messages => matches!(
                        entry.kind,
                        HistoryKind::OutgoingSms
                            | HistoryKind::IncomingSms
                            | HistoryKind::OutgoingMms
                            | HistoryKind::IncomingMms
                    ),
                    HistoryFilter::Calls(filter) => {
                        matches!(
                            entry.kind,
                            HistoryKind::OutgoingCall | HistoryKind::IncomingCall
                        ) && (filter == CallFilter::All || entry.state == HistoryState::Missed)
                    }
                };
                if entry.continuation.is_some_and(|c| {
                    c.total < 2
                        || c.total > 9
                        || c.part >= c.total
                        || entry.partial
                        || entry.kind != HistoryKind::IncomingSms
                        || self.conversation.is_none()
                }) {
                    return false;
                }
                if !matches
                    || entry.partial && entry.kind != HistoryKind::IncomingSms
                    || entry.state == HistoryState::PendingDownload
                        && entry.kind != HistoryKind::IncomingMms
                {
                    return false;
                }
            }
        }
        !self.detail || self.entries.iter().flatten().count() <= 1 && self.next.is_none()
    }
}

impl Drop for HistoryPage {
    fn drop(&mut self) {
        if let Some(cursor) = self.next.as_mut() {
            cursor.payload.zeroize();
        }
        self.next = None;
        self.revision.zeroize();
        if let Some(anchor) = self.conversation.as_mut() {
            anchor.scope.zeroize();
            anchor.value.zeroize();
        }
    }
}
