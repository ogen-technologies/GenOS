//! Private MMS metadata and bounded text ranges. Never URLs or storage handles.
use super::{Command, HistoryId, HistoryState};
use crate::{AppError, Text};
use zeroize::Zeroize;
pub const PARTS: usize = 8;
pub const TEXT_BYTES: usize = 512;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MmsCommand {
    Retrieve {
        id: HistoryId,
        revision: u64,
    },
    ReadPart {
        id: HistoryId,
        revision: u64,
        part: u8,
        offset: u32,
    },
    ClosePart {
        id: HistoryId,
    },
}
impl MmsCommand {
    pub const fn command(self) -> Command {
        match self {
            Self::Retrieve { id, revision } => Command::RetrieveMms { id, revision },
            Self::ReadPart {
                id,
                revision,
                part,
                offset,
            } => Command::ReadMmsPart {
                id,
                revision,
                part,
                offset,
            },
            Self::ClosePart { id } => Command::CloseMmsPart { id },
        }
    }
    pub const fn id(self) -> HistoryId {
        match self {
            Self::Retrieve { id, .. } | Self::ReadPart { id, .. } | Self::ClosePart { id } => id,
        }
    }
}
#[derive(Clone, Eq, PartialEq)]
pub struct MmsPart {
    pub index: u8,
    pub name: Text<64>,
    pub media_type: Text<64>,
    pub bytes: u32,
    /// True only for an admitted decoder, not merely a filename extension.
    pub text_preview: bool,
}
impl Drop for MmsPart {
    fn drop(&mut self) {
        self.name.clear();
        self.media_type.clear();
        self.bytes.zeroize();
    }
}
#[derive(Clone, Eq, PartialEq)]
pub struct MmsPreview {
    pub part: u8,
    pub offset: u32,
    pub next: Option<u32>,
    pub text: Text<TEXT_BYTES>,
    pub error: Option<AppError>,
}
impl Drop for MmsPreview {
    fn drop(&mut self) {
        self.text.clear();
        self.offset.zeroize();
        self.next = None;
    }
}
#[derive(Clone, Eq, PartialEq)]
pub struct MmsDetail {
    pub id: HistoryId,
    pub revision: u64,
    pub state: HistoryState,
    pub subject: Text<64>,
    pub parts: [Option<MmsPart>; PARTS],
    /// False until the service owns an admitted carrier profile and route.
    pub can_retrieve: bool,
    pub network: Text<48>,
    pub preview: Option<MmsPreview>,
}
impl MmsDetail {
    pub fn valid(&self) -> bool {
        self.id.valid()
            && self.revision != 0
            && (!self.can_retrieve
                || self.state == HistoryState::PendingDownload && !self.network.is_empty())
            && self.parts.iter().enumerate().all(|(i, p)| {
                p.as_ref().is_none_or(|p| {
                    (p.index as usize) < PARTS
                        && !p.media_type.is_empty()
                        && self.parts[..i].iter().flatten().all(|q| q.index != p.index)
                })
            })
            && self.preview.as_ref().is_none_or(|v| {
                self.parts.iter().flatten().any(|p| {
                    p.index == v.part
                        && p.text_preview
                        && v.offset <= p.bytes
                        && v.next.is_none_or(|n| n > v.offset && n <= p.bytes)
                })
            })
    }
}
impl Drop for MmsDetail {
    fn drop(&mut self) {
        self.id.scope.zeroize();
        self.id.value.zeroize();
        self.subject.clear();
        self.network.clear();
    }
}
const _: () = assert!(core::mem::size_of::<MmsDetail>() <= 3 * 1024);

impl core::fmt::Debug for MmsDetail {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MmsDetail")
            .field("revision", &self.revision)
            .field("state", &self.state)
            .field("parts", &self.parts.iter().flatten().count())
            .finish_non_exhaustive()
    }
}
impl core::fmt::Debug for MmsPart {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MmsPart")
            .field("index", &self.index)
            .field("bytes", &self.bytes)
            .field("text_preview", &self.text_preview)
            .finish_non_exhaustive()
    }
}
impl core::fmt::Debug for MmsPreview {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MmsPreview")
            .field("part", &self.part)
            .field("offset", &self.offset)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}
