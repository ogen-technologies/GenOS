//! Derived, encrypted conversation index. Only changed journal slots are read.
//! The journal remains authoritative; incomplete index writes are rebuilt safely.
use super::*;
use crate::communication_store::{self as journal, CommunicationManifest, JournalRecord};
const OWNER: AppId = {
    let mut id = [0; 32];
    id[31] = 247;
    AppId(id)
};
const WIRE: usize = 40;
const PER_SHARD: usize = PRIVATE_BYTES / WIRE;
const SHARDS: usize = journal::CAPACITY.div_ceil(PER_SHARD);
const HEADER: usize = 8 + 32 + 8 + 4 + journal::PAGE_COUNT * 8 + SHARDS * 32;
const _: () = assert!(SHARDS < PRIVATE_SLOTS as usize && HEADER <= PRIVATE_BYTES);
mod paged;
/// Public work identity contains no content or peer identity. The supervisor
/// pairs it with the exact presentation request and access epoch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CommunicationWork {
    pub id: u64,
    pub revision: u64,
}
pub(super) enum Index {
    Legacy(Box<LegacyIndex>),
    Paged(Box<paged::Index>),
}
type Heads = ([Option<u64>; 9], u64, [u8; 32]);
struct Meta {
    key: [u8; 32],
    id: u64,
}
impl Meta {
    fn empty() -> Self {
        Self {
            key: [0; 32],
            id: 0,
        }
    }
    fn clear(&mut self) {
        self.key.zeroize();
        self.id.zeroize();
    }
}
impl Drop for Meta {
    fn drop(&mut self) {
        self.clear();
    }
}
pub(super) struct LegacyIndex {
    scope: [u8; 32],
    revision: u64,
    pages: [u64; journal::PAGE_COUNT],
    entries: Vec<Meta>,
    heads: Vec<u16>,
    hashes: [[u8; 32]; SHARDS],
}
const _: () = assert!(
    core::mem::size_of::<LegacyIndex>()
        + journal::CAPACITY * (core::mem::size_of::<Meta>() + core::mem::size_of::<u16>())
        <= 96 * 1024
);
impl Drop for LegacyIndex {
    fn drop(&mut self) {
        // Retain/sort may leave moved identities beyond len. Initialize and
        // zeroize all allocated slots, not merely today's live entries.
        self.entries
            .resize_with(self.entries.capacity(), Meta::empty);
        for entry in &mut self.entries {
            entry.clear();
        }
        self.heads.resize(self.heads.capacity(), 0);
        self.heads.zeroize();
        self.scope.zeroize();
        self.pages.zeroize();
        self.hashes.zeroize();
        self.revision.zeroize();
    }
}
fn key(record: &JournalRecord) -> [u8; 32] {
    let mut value = Zeroizing::new([0u8; 128]);
    value[..16].copy_from_slice(b"ogen.thread.v1\0\0");
    if record.stable_sim == [0; 32] || record.number.is_empty() {
        // Unknown legacy provenance must never merge distinct SIMs/parties.
        value[16..56].copy_from_slice(&record.id.to_bytes());
        return gen_crypto::digest(&value[..56]);
    }
    value[16..48].copy_from_slice(&record.stable_sim);
    let mut n = 48;
    for byte in record
        .number
        .as_str()
        .bytes()
        .filter(|b| !b" ()-".contains(b))
    {
        value[n] = byte;
        n += 1;
    }
    gen_crypto::digest(&value[..n])
}
impl LegacyIndex {
    fn new(scope: [u8; 32]) -> Result<Box<Self>, AppError> {
        let mut entries = Vec::new();
        entries
            .try_reserve_exact(journal::CAPACITY)
            .map_err(|_| AppError::Capacity)?;
        let mut heads = Vec::new();
        heads
            .try_reserve_exact(journal::CAPACITY)
            .map_err(|_| AppError::Capacity)?;
        Ok(Box::new(Self {
            scope,
            revision: 0,
            pages: [0; journal::PAGE_COUNT],
            entries,
            heads,
            hashes: [[0; 32]; SHARDS],
        }))
    }
    fn group(&mut self) {
        self.heads.clear();
        self.heads.extend(
            self.entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.id != 0)
                .map(|(i, _)| i as u16),
        );
        self.heads.sort_unstable_by(|a, b| {
            let (a, b) = (
                &self.entries[usize::from(*a)],
                &self.entries[usize::from(*b)],
            );
            a.key.cmp(&b.key).then_with(|| b.id.cmp(&a.id))
        });
        self.heads.dedup_by(|a, b| {
            self.entries[usize::from(*a)].key == self.entries[usize::from(*b)].key
        });
        self.heads
            .sort_unstable_by_key(|i| core::cmp::Reverse(self.entries[usize::from(*i)].id));
    }
    fn encode_shard(&self, slot: usize, out: &mut [u8; PRIVATE_BYTES]) -> usize {
        out.fill(0);
        let start = slot * PER_SHARD;
        let count = self.entries.len().saturating_sub(start).min(PER_SHARD);
        for (entry, wire) in self
            .entries
            .iter()
            .skip(start)
            .take(count)
            .zip(out.chunks_exact_mut(WIRE))
        {
            wire[..32].copy_from_slice(&entry.key);
            wire[32..40].copy_from_slice(&entry.id.to_le_bytes());
        }
        count * WIRE
    }
}
impl<D: BlockDevice> Runtime<D> {
    fn load_conversation_index(
        &mut self,
        manifest: &CommunicationManifest,
    ) -> Result<Box<LegacyIndex>, AppError> {
        let header = self.read_owned(OWNER, 0)?;
        if header.len() != HEADER
            || &header[..8] != b"OGCI\x01\0\0\0"
            || header[8..40] != manifest.scope
        {
            return Err(AppError::Invalid);
        }
        let mut index = LegacyIndex::new(manifest.scope)?;
        index.revision =
            u64::from_le_bytes(header[40..48].try_into().map_err(|_| AppError::Invalid)?);
        let count =
            u32::from_le_bytes(header[48..52].try_into().map_err(|_| AppError::Invalid)?) as usize;
        if count > journal::CAPACITY {
            return Err(AppError::Invalid);
        }
        let mut at = 52;
        for value in &mut index.pages {
            *value = u64::from_le_bytes(
                header[at..at + 8]
                    .try_into()
                    .map_err(|_| AppError::Invalid)?,
            );
            at += 8;
        }
        for hash in &mut index.hashes {
            hash.copy_from_slice(&header[at..at + 32]);
            at += 32;
        }
        for slot in 0..count.div_ceil(PER_SHARD) {
            self.checkpoint()?;
            let bytes = self.read_owned(OWNER, slot as u32 + 1)?;
            let expected = (count - slot * PER_SHARD).min(PER_SHARD) * WIRE;
            if bytes.len() != expected || gen_crypto::digest(&bytes) != index.hashes[slot] {
                return Err(AppError::Invalid);
            }
            for wire in bytes.chunks_exact(WIRE) {
                let id =
                    u64::from_le_bytes(wire[32..40].try_into().map_err(|_| AppError::Invalid)?);
                if id == 0 && wire[..32] != [0; 32] {
                    return Err(AppError::Invalid);
                }
                let mut key = [0; 32];
                key.copy_from_slice(&wire[..32]);
                index.entries.push(Meta { key, id });
            }
        }
        index.heads.extend(
            index
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.id != 0)
                .map(|(i, _)| i as u16),
        );
        // The authenticated layout is derived, but malformed duplicate IDs are
        // still rejected before producing any projection.
        index
            .heads
            .sort_unstable_by_key(|i| index.entries[usize::from(*i)].id);
        if index.heads.windows(2).any(|pair| {
            index.entries[usize::from(pair[0])].id == index.entries[usize::from(pair[1])].id
        }) {
            return Err(AppError::Invalid);
        }
        index.group();
        Ok(index)
    }
    fn save_conversation_index(&mut self, index: &mut LegacyIndex) -> Result<(), AppError> {
        let mut shard = Zeroizing::new([0; PRIVATE_BYTES]);
        for slot in 0..index.entries.len().div_ceil(PER_SHARD) {
            self.checkpoint()?;
            let n = index.encode_shard(slot, &mut shard);
            let hash = gen_crypto::digest(&shard[..n]);
            if hash != index.hashes[slot] {
                self.write_owned(OWNER, slot as u32 + 1, &shard[..n])?;
                index.hashes[slot] = hash;
            }
        }
        let mut header = Zeroizing::new([0; PRIVATE_BYTES]);
        header[..8].copy_from_slice(b"OGCI\x01\0\0\0");
        header[8..40].copy_from_slice(&index.scope);
        header[40..48].copy_from_slice(&index.revision.to_le_bytes());
        header[48..52].copy_from_slice(&(index.entries.len() as u32).to_le_bytes());
        let mut at = 52;
        for version in index.pages {
            header[at..at + 8].copy_from_slice(&version.to_le_bytes());
            at += 8;
        }
        for hash in index.hashes {
            header[at..at + 32].copy_from_slice(&hash);
            at += 32;
        }
        // Publication last. Crash between shards and header => digest mismatch
        // on reload, so derive again from the authenticated journal.
        self.write_owned(OWNER, 0, &header[..HEADER])
    }
    fn legacy_conversation_heads(&mut self, before: Option<(u64, u64)>) -> Result<Heads, AppError> {
        let manifest = self.communication_manifest()?;
        if before.is_some_and(|(revision, _)| revision != manifest.revision) {
            return Err(AppError::StaleInstance);
        }
        let mut index = match self.conversations.take().and_then(|index| match *index {
            Index::Legacy(index) if index.scope == manifest.scope => Some(index),
            _ => None,
        }) {
            Some(index) => index,
            None => match self.load_conversation_index(&manifest) {
                Ok(index) => index,
                Err(AppError::Locked | AppError::StaleInstance) => return Err(AppError::Locked),
                Err(_) => LegacyIndex::new(manifest.scope)?,
            },
        };
        let changed = index.revision != manifest.revision;
        if changed {
            for slot in 0..journal::PAGE_COUNT {
                if index.pages[slot] == manifest.pages[slot] {
                    continue;
                }
                self.checkpoint()?;
                let records = self.read_communication_slot(&manifest, slot)?;
                let start = slot * journal::PAGE_RECORDS;
                let required = start + journal::PAGE_RECORDS;
                if index.entries.len() < required {
                    index.entries.resize_with(required, Meta::empty);
                }
                for entry in &mut index.entries[start..required] {
                    entry.clear();
                }
                for (entry, record) in
                    index.entries[start..required]
                        .iter_mut()
                        .zip(records.iter().filter(|record| {
                            matches!(
                                record.kind,
                                journal::Kind::IncomingSms
                                    | journal::Kind::OutgoingSms
                                    | journal::Kind::IncomingMms
                                    | journal::Kind::OutgoingMms
                            )
                        }))
                {
                    *entry = Meta {
                        key: key(record),
                        id: record.id.value(),
                    };
                }
                index.pages[slot] = manifest.pages[slot];
            }
            while index.entries.last().is_some_and(|entry| entry.id == 0) {
                index.entries.pop();
            }
            index.revision = manifest.revision;
            index.group();
            // The derived cache is optional: a full store must not prevent
            // reading an already authenticated message. Keep the in-memory
            // cache; a later restart may rebuild it if publication failed.
            if let Err(AppError::Locked | AppError::StaleInstance) =
                self.save_conversation_index(&mut index)
            {
                return Err(AppError::Locked);
            }
        }
        let mut heads = [None; 9];
        for (target, id) in heads.iter_mut().zip(
            index
                .heads
                .iter()
                .map(|i| index.entries[usize::from(*i)].id)
                .filter(|id| before.is_none_or(|(_, before)| *id < before)),
        ) {
            *target = Some(id);
        }
        self.checkpoint()?;
        self.conversations = Some(Box::new(Index::Legacy(index)));
        Ok((heads, manifest.revision, manifest.scope))
    }
}

impl<D: BlockDevice> Runtime<D> {
    pub fn communication_pending(&self) -> Option<CommunicationWork> {
        match self.conversations.as_deref() {
            Some(Index::Paged(index)) => index.pending(),
            _ => None,
        }
    }
    /// Called only after the supervisor matches presentation generation/epoch.
    /// Dropping the private bounded cache requires no storage access.
    pub fn cancel_communication_pending(&mut self) {
        if self.communication_pending().is_some() {
            self.conversations = None;
        }
    }
    pub(super) fn conversation_heads(
        &mut self,
        before: Option<(u64, u64)>,
    ) -> Result<Heads, AppError> {
        if self.store.version() == gen_storage::Version::V2 {
            self.paged_conversation_heads(before)
        } else {
            self.legacy_conversation_heads(before)
        }
    }
}
