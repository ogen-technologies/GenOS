//! Privileged staged blobs for MMS/RSP. No operation is exposed through PRIVATE_READ.
//! OGSTv1 quotas remain explicit: four 300 KiB blobs and sixteen checkpoints.
//! Directory slots are reserved before transport, and every append additionally
//! admits its actual physical write without implicit compaction.
use super::*;
use alloc::vec;
mod collections;
pub use collections::PageCursor;
use gen_crypto::blob::{SEGMENT_BYTES, SegmentContext};
use gen_storage::collection::{CollectionId, RecordKey};
use gen_storage::{ObjectId, ReservationId, Version, WritePlan};
use gen_telephony::{
    Error,
    private_io::{Blob, BlobId, CHECKPOINT_BYTES, CHUNK_BYTES, Store},
};
use sha2::{Digest, Sha256};

pub const MAX_BLOB_BYTES: usize = 300 * 1024;
pub const BLOB_CAPACITY: usize = 4;
const PARTS: usize = MAX_BLOB_BYTES.div_ceil(SEGMENT_BYTES);
const CHECKPOINTS: usize = 16;
const OWNER: AppId = {
    let mut b = [0; 32];
    b[31] = 248;
    AppId(b)
};
const LEGACY_INDEX_BYTES: usize = 16 + BLOB_CAPACITY * (49 + PARTS * 8) + CHECKPOINTS * 24;
const INDEX_BYTES: usize = LEGACY_INDEX_BYTES + 8;
const _: () = assert!(INDEX_BYTES < gen_crypto::MAX_RECORD);

#[derive(Clone, Copy)]
struct Manifest {
    id: u64,
    maximum: u32,
    length: u32,
    sealed: bool,
    hash: [u8; 32],
    revisions: [u64; PARTS],
}
impl Default for Manifest {
    fn default() -> Self {
        Self {
            id: 0,
            maximum: 0,
            length: 0,
            sealed: false,
            hash: [0; 32],
            revisions: [0; PARTS],
        }
    }
}
impl Manifest {
    fn encode_archive(&self) -> Zeroizing<Vec<u8>> {
        let mut b = Zeroizing::new(Vec::with_capacity(56 + PARTS * 8));
        b.extend_from_slice(b"OGBM\x01\0\0\0");
        b.extend_from_slice(&self.id.to_le_bytes());
        b.extend_from_slice(&self.maximum.to_le_bytes());
        b.extend_from_slice(&self.length.to_le_bytes());
        b.extend_from_slice(&self.hash);
        for r in self.revisions {
            b.extend_from_slice(&r.to_le_bytes())
        }
        b
    }
    fn decode_archive(bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.len() != 56 + PARTS * 8 || &bytes[..8] != b"OGBM\x01\0\0\0" {
            return Err(AppError::Invalid);
        }
        let mut r = Reader(&bytes[8..]);
        let mut m = Self {
            id: r.u64()?,
            maximum: r.u32()?,
            length: r.u32()?,
            sealed: true,
            ..Self::default()
        };
        m.hash.copy_from_slice(r.take(32)?);
        for revision in &mut m.revisions {
            *revision = r.u64()?;
        }
        let count = (m.length as usize).div_ceil(SEGMENT_BYTES);
        if m.id == 0
            || m.maximum == 0
            || m.maximum as usize > MAX_BLOB_BYTES
            || m.length > m.maximum
            || m.revisions[..count].contains(&0)
            || m.revisions[count..].iter().any(|r| *r != 0)
        {
            return Err(AppError::Invalid);
        }
        Ok(m)
    }
}
#[derive(Clone, Copy, Default)]
struct Checkpoint {
    operation: u64,
    revision: u64,
    storage_revision: u64,
}
struct Index {
    next: u64,
    next_operation: u64,
    blobs: [Manifest; BLOB_CAPACITY],
    checkpoints: [Checkpoint; CHECKPOINTS],
}
impl Default for Index {
    fn default() -> Self {
        Self {
            next: 1,
            next_operation: 1,
            blobs: [Manifest::default(); BLOB_CAPACITY],
            checkpoints: [Checkpoint::default(); CHECKPOINTS],
        }
    }
}
impl Index {
    fn encode(&self) -> Zeroizing<Vec<u8>> {
        let mut b = Zeroizing::new(Vec::with_capacity(INDEX_BYTES));
        b.extend_from_slice(b"OGBL\x02\0\0\0");
        b.extend_from_slice(&self.next.to_le_bytes());
        b.extend_from_slice(&self.next_operation.to_le_bytes());
        for m in &self.blobs {
            b.extend_from_slice(&m.id.to_le_bytes());
            b.extend_from_slice(&m.maximum.to_le_bytes());
            b.extend_from_slice(&m.length.to_le_bytes());
            b.push(u8::from(m.sealed));
            b.extend_from_slice(&m.hash);
            for r in m.revisions {
                b.extend_from_slice(&r.to_le_bytes());
            }
        }
        for c in self.checkpoints {
            for v in [c.operation, c.revision, c.storage_revision] {
                b.extend_from_slice(&v.to_le_bytes());
            }
        }
        b
    }
    fn decode(b: &[u8]) -> Result<Self, AppError> {
        // Manifest is 49 bytes plus per-segment revisions. Exact framing rejects
        // both truncation and appended data before any index-directed I/O.
        let legacy = b.get(..8) == Some(b"OGBL\x01\0\0\0");
        if b.len()
            != if legacy {
                LEGACY_INDEX_BYTES
            } else {
                INDEX_BYTES
            }
            || (!legacy && b.get(..8) != Some(b"OGBL\x02\0\0\0"))
        {
            return Err(AppError::Invalid);
        }
        let mut r = Reader(&b[8..]);
        let mut index = Self {
            next: r.u64()?,
            ..Self::default()
        };
        if !legacy {
            index.next_operation = r.u64()?;
        }
        if index.next == 0 || index.next_operation == 0 {
            return Err(AppError::Invalid);
        }
        for slot in 0..BLOB_CAPACITY {
            let mut m = Manifest {
                id: r.u64()?,
                maximum: r.u32()?,
                length: r.u32()?,
                ..Manifest::default()
            };
            m.sealed = match r.take(1)?[0] {
                0 => false,
                1 => true,
                _ => return Err(AppError::Invalid),
            };
            m.hash.copy_from_slice(r.take(32)?);
            for rev in &mut m.revisions {
                *rev = r.u64()?;
            }
            if m.id == 0 {
                if m.maximum != 0
                    || m.length != 0
                    || m.sealed
                    || m.hash != [0; 32]
                    || m.revisions != [0; PARTS]
                {
                    return Err(AppError::Invalid);
                }
            } else {
                if m.id >= index.next
                    || m.maximum == 0
                    || m.maximum as usize > MAX_BLOB_BYTES
                    || m.length > m.maximum
                    || index.blobs[..slot].iter().any(|v| v.id == m.id)
                {
                    return Err(AppError::Invalid);
                }
                let used = (m.length as usize).div_ceil(SEGMENT_BYTES);
                if m.revisions[..used].contains(&0)
                    || m.revisions[used..].iter().any(|v| *v != 0)
                    || (!m.sealed && m.hash != [0; 32])
                {
                    return Err(AppError::Invalid);
                }
            }
            index.blobs[slot] = m;
        }
        for slot in 0..CHECKPOINTS {
            let c = Checkpoint {
                operation: r.u64()?,
                revision: r.u64()?,
                storage_revision: r.u64()?,
            };
            if (c.operation == 0 && (c.revision != 0 || c.storage_revision != 0))
                || (c.operation != 0
                    && ((legacy && c.revision == 0)
                        || c.storage_revision == 0
                        || (!legacy && c.operation >= index.next_operation)
                        || index.checkpoints[..slot]
                            .iter()
                            .any(|p| p.operation == c.operation)))
            {
                return Err(AppError::Invalid);
            }
            if legacy && c.operation != 0 {
                index.next_operation = index
                    .next_operation
                    .max(c.operation.checked_add(1).ok_or(AppError::Capacity)?);
            }
            index.checkpoints[slot] = c;
        }
        Ok(index)
    }
    fn find(&self, id: BlobId) -> Result<usize, AppError> {
        self.blobs
            .iter()
            .position(|m| m.id == id.0 && id.0 != 0)
            .ok_or(AppError::NotFound)
    }
}
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], AppError> {
        let b = self.0.get(..n).ok_or(AppError::Invalid)?;
        self.0 = &self.0[n..];
        Ok(b)
    }
    fn u64(&mut self) -> Result<u64, AppError> {
        Ok(u64::from_le_bytes(
            self.take(8)?.try_into().map_err(|_| AppError::Invalid)?,
        ))
    }
    fn u32(&mut self) -> Result<u32, AppError> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().map_err(|_| AppError::Invalid)?,
        ))
    }
}

/// Public metadata only within the trusted worker, never an application projection.
#[derive(Clone, Copy)]
pub struct BlobSummary {
    pub id: BlobId,
    pub maximum: u32,
    pub length: u32,
    pub sealed: bool,
}
#[derive(Clone, Copy)]
pub struct CheckpointSummary {
    pub operation: u64,
    pub revision: u64,
}
/// A GC decision must parse *every* checkpoint with its protocol owner first.
/// Private scope/generation bind this inventory to the exact observed state.
pub struct Inventory {
    scope: [u8; 32],
    generation: u64,
    pub blobs: [Option<BlobSummary>; BLOB_CAPACITY],
    pub checkpoints: [Option<CheckpointSummary>; CHECKPOINTS],
    /// True means checkpoint_page must be continued; this snapshot is not a full inventory.
    pub more_checkpoints: bool,
    /// V2 sealed blobs are paged independently via archived_blob_page.
    pub archives_separate: bool,
}
/// Borrow only in the service worker; never retain across scope changes or use in SVC.
#[derive(Clone, Copy)]
struct BlobObject {
    id: ObjectId,
    key: RecordKey,
}
struct QuotaChanges {
    reserve: Vec<(ReservationId, u64)>,
    release: Vec<ReservationId>,
    consume: Option<ReservationId>,
}
impl QuotaChanges {
    fn none() -> Self {
        Self {
            reserve: Vec::new(),
            release: Vec::new(),
            consume: None,
        }
    }
}
pub struct PrivateBlobStore<'a, D: BlockDevice> {
    runtime: &'a mut Runtime<D>,
}
impl<D: BlockDevice> Runtime<D> {
    pub fn private_blob_store(&mut self) -> PrivateBlobStore<'_, D> {
        PrivateBlobStore { runtime: self }
    }
}
impl<D: BlockDevice> PrivateBlobStore<'_, D> {
    fn object(&mut self, slot: u32) -> Result<([u8; 32], BlobObject), AppError> {
        self.runtime.checkpoint()?;
        if self.runtime.temporary_data() {
            return Err(AppError::Denied);
        }
        let (scope, id) = self.runtime.private_scope(OWNER, slot)?;
        let mut key = [0; 16];
        key[12..].copy_from_slice(&slot.to_be_bytes());
        Ok((
            scope,
            BlobObject {
                id,
                key: RecordKey(key),
            },
        ))
    }
    fn collection(&mut self) -> Result<Option<CollectionId>, AppError> {
        if self.runtime.store.version() != Version::V2 {
            return Ok(None);
        }
        let (_, legacy) = self.runtime.private_scope(OWNER, 0)?;
        let (_, root) = self.runtime.private_scope(OWNER, u32::MAX)?;
        if self.runtime.store.contains(legacy) {
            if self.runtime.store.contains(root) {
                return Err(AppError::Storage);
            }
            return Ok(None);
        }
        if !self.runtime.store.contains(root) {
            for slot in (1..=BLOB_CAPACITY * PARTS)
                .map(|n| n as u32)
                .chain(200..200 + CHECKPOINTS as u32)
            {
                let (_, id) = self.runtime.private_scope(OWNER, slot)?;
                if self.runtime.store.contains(id) {
                    return Err(AppError::Storage);
                }
            }
        }
        Ok(Some(CollectionId(root)))
    }
    fn read_object(&mut self, id: BlobObject) -> Result<gen_storage::Object, AppError> {
        if let Some(c) = self.collection()? {
            let mut bytes = vec![0; gen_storage::collection::MAX_VALUE_BYTES];
            let (revision, length) = self
                .runtime
                .store
                .read_member_into(c, id.key, &mut bytes)
                .map_err(storage)?;
            bytes.truncate(length);
            Ok(gen_storage::Object { revision, bytes })
        } else {
            self.runtime.store.read(id.id).map_err(storage)
        }
    }
    fn contains_object(&mut self, id: BlobObject) -> Result<bool, AppError> {
        if let Some(c) = self.collection()? {
            let mut scratch = vec![0; gen_storage::collection::MAX_VALUE_BYTES];
            match self.runtime.store.read_member_into(c, id.key, &mut scratch) {
                Ok(_) => Ok(true),
                Err(StoreError::NotFound) => Ok(false),
                Err(e) => Err(storage(e)),
            }
        } else {
            Ok(self.runtime.store.contains(id.id))
        }
    }
    fn archive_object(&mut self, blob: BlobId) -> Result<([u8; 32], BlobObject), AppError> {
        self.keyed_object(1, blob.0)
    }
    fn part_object(&mut self, slot: usize, blob: u64, part: usize) -> Result<BlobObject, AppError> {
        let (_, mut object) = self.object((1 + slot * PARTS + part) as u32)?;
        if self.collection()?.is_some() {
            let mut key = [0; 16];
            key[0] = 2;
            key[1..9].copy_from_slice(&blob.to_be_bytes());
            key[12..16].copy_from_slice(&(part as u32).to_be_bytes());
            object.key = RecordKey(key);
        }
        Ok(object)
    }
    fn manifest(
        &mut self,
        index: &Index,
        blob: BlobId,
    ) -> Result<(Option<usize>, Manifest), AppError> {
        if let Ok(slot) = index.find(blob) {
            return Ok((Some(slot), index.blobs[slot]));
        }
        if self.collection()?.is_none() || blob.0 >= index.next {
            return Err(AppError::NotFound);
        }
        let (scope, object) = self.archive_object(blob)?;
        let saved = self.read_object(object)?;
        let clear = self
            .runtime
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .decrypt_scoped(&scope, &object.id.0, saved.revision, &saved.bytes)?;
        let manifest = Manifest::decode_archive(&clear)?;
        if manifest.id != blob.0 {
            return Err(AppError::Authentication);
        }
        Ok((None, manifest))
    }
    fn quota_id(&mut self, operation: u64, checkpoint: bool) -> Result<ReservationId, AppError> {
        let (_, owner) = self
            .runtime
            .private_scope(OWNER, if checkpoint { u32::MAX - 1 } else { u32::MAX })?;
        Ok(ReservationId { owner, operation })
    }
    fn index(&mut self) -> Result<([u8; 32], BlobObject, Index), AppError> {
        let (scope, id) = self.object(0)?;
        let index = match self.read_object(id) {
            Ok(saved) => Index::decode(
                &self
                    .runtime
                    .vault
                    .as_mut()
                    .ok_or(AppError::Locked)?
                    .decrypt_scoped(&scope, &id.id.0, saved.revision, &saved.bytes)?,
            )?,
            Err(AppError::NotFound) => {
                // Never silently reset a lost manifest over surviving objects.
                for slot in (1..=BLOB_CAPACITY * PARTS)
                    .map(|n| n as u32)
                    .chain(200..200 + CHECKPOINTS as u32)
                {
                    let (_, id) = self.object(slot)?;
                    if self.contains_object(id)? {
                        return Err(AppError::Storage);
                    }
                }
                Index::default()
            }
            Err(e) => return Err(e),
        };
        Ok((scope, id, index))
    }
    fn commit_quota(
        &mut self,
        scope: [u8; 32],
        id: BlobObject,
        index: &Index,
        mut writes: Vec<(BlobObject, Vec<u8>)>,
        remove: &[BlobObject],
        quota: QuotaChanges,
    ) -> Result<(), AppError> {
        let collection = self.collection()?;
        let revision = self
            .runtime
            .store
            .generation()
            .checked_add(1)
            .ok_or(AppError::Capacity)?;
        let cipher = self
            .runtime
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .encrypt_scoped(&scope, &id.id.0, revision, &index.encode())?;
        writes.push((id, cipher));
        let mut plan = WritePlan::new();
        for (id, b) in &writes {
            if let Some(c) = collection {
                plan.reserve_member(c, id.key, b.len()).map_err(storage)?;
            } else {
                plan.reserve(id.id, b.len()).map_err(storage)?;
            }
        }
        if let Some(c) = collection {
            for id in remove {
                plan.remove_member(c, id.key).map_err(storage)?;
            }
        }
        self.runtime.checkpoint()?;
        let result = (|| {
            let mut tx = if let Some(claim) = quota.consume {
                self.runtime.store.begin_reserved(plan, claim)
            } else {
                self.runtime.store.begin_bounded(plan)
            }
            .map_err(storage)?;
            if tx.revision() != revision {
                return Err(AppError::StaleInstance);
            }
            for claim in &quota.release {
                tx.release_quota(*claim);
            }
            for id in remove {
                if let Some(c) = collection {
                    tx.remove_member(c, id.key).map_err(storage)?;
                } else {
                    tx.remove(id.id);
                }
            }
            for (id, b) in &writes {
                if let Some(c) = collection {
                    tx.put_member(c, id.key, b).map_err(storage)?;
                } else {
                    tx.put(id.id, b).map_err(storage)?;
                }
            }
            for (claim, bytes) in quota.reserve {
                tx.reserve_quota(claim, bytes).map_err(storage)?;
            }
            tx.commit().map_err(storage)
        })();
        if result == Err(AppError::Storage) {
            self.runtime.invalidate_private_state();
        }
        result
    }
    fn part(
        &mut self,
        scope: [u8; 32],
        slot: usize,
        m: &Manifest,
        part: usize,
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let id = self.part_object(slot, m.id, part)?;
        let saved = self.read_object(id)?;
        if saved.revision != m.revisions[part] {
            return Err(AppError::Authentication);
        }
        let length = (m.length as usize - part * SEGMENT_BYTES).min(SEGMENT_BYTES);
        let context = SegmentContext {
            scope,
            blob: blob_key(m.id),
            revision: saved.revision,
            index: part as u32,
            plaintext_length: length as u32,
        };
        self.runtime
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .decrypt_blob_segment(context, &saved.bytes)
    }
    fn range(
        &mut self,
        scope: [u8; 32],
        slot: usize,
        m: &Manifest,
        offset: usize,
        out: &mut [u8],
    ) -> Result<usize, AppError> {
        if out.len() > CHUNK_BYTES || offset > m.length as usize {
            return Err(AppError::Invalid);
        }
        let n = out.len().min(m.length as usize - offset);
        let mut copied = 0;
        while copied < n {
            let at = offset + copied;
            let part = at / SEGMENT_BYTES;
            let clear = self.part(scope, slot, m, part)?;
            let start = at % SEGMENT_BYTES;
            let count = (n - copied).min(clear.len() - start);
            out[copied..copied + count].copy_from_slice(&clear[start..start + count]);
            copied += count;
            self.runtime.checkpoint()?;
        }
        Ok(n)
    }
    /// A worker calls this after restart before accepting new MMS/RSP work.
    /// Published blobs and checkpoints are preserved; at most four staging
    /// objects are retired, with one atomic transaction per object.
    pub fn discard_staged_blobs(&mut self) -> Result<usize, Error> {
        let (_, _, index) = self.index().map_err(error)?;
        let mut count = 0;
        for m in index.blobs {
            if m.id != 0 && !m.sealed {
                self.discard(BlobId(m.id))?;
                count += 1;
            }
        }
        Ok(count)
    }
    pub fn inventory(&mut self) -> Result<Inventory, Error> {
        let (scope, _, index) = self.index().map_err(error)?;
        let collection = self.collection().map_err(error)?.is_some();
        let mut checkpoints = core::array::from_fn(|n| {
            let c = index.checkpoints[n];
            (c.operation != 0).then_some(CheckpointSummary {
                operation: c.operation,
                revision: c.revision,
            })
        });
        let mut more_checkpoints = false;
        if collection {
            let (_, cursor) = self.checkpoint_page(None, &mut checkpoints[..8])?;
            if cursor.is_some() {
                let (_, next) = self.checkpoint_page(cursor, &mut checkpoints[8..])?;
                more_checkpoints = next.is_some();
            }
        }
        Ok(Inventory {
            scope,
            generation: self.runtime.store.generation(),
            blobs: core::array::from_fn(|n| {
                let m = index.blobs[n];
                (m.id != 0).then_some(BlobSummary {
                    id: BlobId(m.id),
                    maximum: m.maximum,
                    length: m.length,
                    sealed: m.sealed,
                })
            }),
            checkpoints,
            more_checkpoints,
            archives_separate: collection,
        })
    }
    /// Supervisor-only GC primitive. The caller supplies the orphan decision
    /// after parsing all known checkpoint protocols. Unknown/invalid checkpoints
    /// must postpone GC. A mutation or scope change invalidates the decision.
    pub fn discard_if_current(&mut self, id: BlobId, snapshot: &Inventory) -> Result<(), Error> {
        let (scope, _) = self.object(0).map_err(error)?;
        if scope != snapshot.scope || self.runtime.store.generation() != snapshot.generation {
            return Err(Error::Stale);
        }
        if !snapshot.blobs.iter().flatten().any(|b| b.id == id) {
            return Err(Error::Unavailable);
        }
        self.discard(id)
    }
    /// Retire only after the protocol owner has durably confirmed that no
    /// subsequent operation needs this checkpoint. Unknown states are retained.
    /// The monotone allocator is not rewound, so the identity cannot be revived.
    pub fn retire_checkpoint_record(&mut self, operation: u64) -> Result<(), Error> {
        if self.collection().map_err(error)?.is_some() {
            return self.retire_operation_v2(operation).map_err(error);
        }
        let result = (|| {
            if operation == 0 {
                return Err(AppError::Invalid);
            }
            let (scope, id, mut index) = self.index()?;
            let Some(slot) = index
                .checkpoints
                .iter()
                .position(|c| c.operation == operation)
            else {
                return if operation < index.next_operation {
                    Ok(())
                } else {
                    Err(AppError::NotFound)
                };
            };
            let object = self.object(200 + slot as u32)?.1;
            index.checkpoints[slot] = Checkpoint::default();
            let mut quota = QuotaChanges::none();
            if self.collection()?.is_some() {
                quota.release.push(self.quota_id(operation, true)?);
            }
            self.commit_quota(scope, id, &index, Vec::new(), &[object], quota)
        })();
        result.map_err(error)
    }
    pub fn checkpoint_record(
        &mut self,
        operation: u64,
    ) -> Result<(u64, Zeroizing<Vec<u8>>), Error> {
        if self.collection().map_err(error)?.is_some() {
            let (revision, bytes) = self.operation_record(operation).map_err(error)?;
            return if revision == 0 {
                Err(Error::Unavailable)
            } else {
                Ok((revision, bytes))
            };
        }
        let (scope, _, index) = self.index().map_err(error)?;
        let slot = index
            .checkpoints
            .iter()
            .position(|c| c.operation == operation && operation != 0)
            .ok_or(Error::Unavailable)?;
        let c = index.checkpoints[slot];
        let (_, id) = self.object(200 + slot as u32).map_err(error)?;
        let saved = self.read_object(id).map_err(error)?;
        if saved.revision != c.storage_revision {
            return Err(Error::Rejected);
        }
        if c.revision == 0 {
            return if saved.bytes.is_empty() {
                Err(Error::Unavailable)
            } else {
                Err(Error::Rejected)
            };
        }
        let b = self
            .runtime
            .vault
            .as_mut()
            .ok_or(Error::Locked)?
            .decrypt_scoped(&scope, &id.id.0, saved.revision, &saved.bytes)
            .map_err(error)?;
        if b.len() > CHECKPOINT_BYTES {
            return Err(Error::Bounds);
        }
        Ok((c.revision, b))
    }
}
fn blob_key(id: u64) -> [u8; 32] {
    let mut b = [0; 32];
    b[..8].copy_from_slice(&id.to_le_bytes());
    b[8..16].copy_from_slice(b"OGBLDATA");
    b
}
fn error(e: AppError) -> Error {
    match e {
        AppError::Locked => Error::Locked,
        AppError::Denied => Error::Forbidden,
        AppError::Capacity => Error::Exhausted,
        AppError::Busy => Error::Busy,
        AppError::Storage => Error::OutcomeUnknown,
        AppError::StaleInstance => Error::Stale,
        AppError::NotFound => Error::Unavailable,
        _ => Error::Invalid,
    }
}

impl<D: BlockDevice> Store for PrivateBlobStore<'_, D> {
    fn retire_checkpoint(&mut self, operation: u64) -> Result<(), Error> {
        self.retire_checkpoint_record(operation)
    }
    fn reserve_operations<const N: usize>(&mut self) -> Result<[u64; N], Error> {
        if self.collection().map_err(error)?.is_some() {
            return self.reserve_operations_v2::<N>().map_err(error);
        }
        let result = (|| {
            if N == 0 || N > CHECKPOINTS {
                return Err(AppError::Invalid);
            }
            let (scope, id, mut index) = self.index()?;
            if index
                .checkpoints
                .iter()
                .filter(|c| c.operation == 0)
                .count()
                < N
            {
                return Err(AppError::Capacity);
            }
            let first = index.next_operation;
            index.next_operation = first.checked_add(N as u64).ok_or(AppError::Capacity)?;
            let storage_revision = self
                .runtime
                .store
                .generation()
                .checked_add(1)
                .ok_or(AppError::Capacity)?;
            let mut allocated = [0; N];
            let mut writes = Vec::with_capacity(N);
            for (offset, operation) in allocated.iter_mut().enumerate() {
                *operation = first + offset as u64;
                let slot = index
                    .checkpoints
                    .iter()
                    .position(|c| c.operation == 0)
                    .ok_or(AppError::Capacity)?;
                index.checkpoints[slot] = Checkpoint {
                    operation: *operation,
                    revision: 0,
                    storage_revision,
                };
                writes.push((self.object(200 + slot as u32)?.1, Vec::new()));
            }
            let mut quota = QuotaChanges::none();
            if self.collection()?.is_some() {
                for operation in allocated {
                    quota.reserve.push((
                        self.quota_id(operation, true)?,
                        (gen_crypto::MAX_RECORD * 2 + 65536) as u64,
                    ));
                }
            }
            self.commit_quota(scope, id, &index, writes, &[], quota)?;
            Ok(allocated)
        })();
        result.map_err(error)
    }
    fn read_checkpoint(
        &mut self,
        operation: u64,
        output: &mut [u8],
    ) -> Result<Option<(u64, usize)>, Error> {
        if output.len() > CHECKPOINT_BYTES {
            return Err(Error::Bounds);
        }
        output.fill(0);
        if operation == 0 {
            return Err(Error::Invalid);
        }
        let (revision, bytes) = match self.checkpoint_record(operation) {
            Ok(v) => v,
            Err(Error::Unavailable) => return Ok(None),
            Err(e) => return Err(e),
        };
        if bytes.len() > output.len() {
            return Err(Error::Bounds);
        }
        self.runtime.checkpoint().map_err(error)?;
        output[..bytes.len()].copy_from_slice(&bytes);
        Ok(Some((revision, bytes.len())))
    }
    fn reserve(&mut self, maximum: u32) -> Result<BlobId, Error> {
        let result = (|| {
            if maximum == 0 || maximum as usize > MAX_BLOB_BYTES {
                return Err(AppError::Capacity);
            }
            let (scope, id, mut index) = self.index()?;
            let slot = index
                .blobs
                .iter()
                .position(|m| m.id == 0)
                .ok_or(AppError::Capacity)?;
            let value = index.next;
            index.next = value.checked_add(1).ok_or(AppError::Capacity)?;
            index.blobs[slot] = Manifest {
                id: value,
                maximum,
                ..Manifest::default()
            };
            let collection = self.collection()?.is_some();
            if !collection {
                // Admit the maximum encrypted size before transport starts. This is
                // conservative upfront admission, not a promise against other
                // owners consuming the shared append-only bank in the meantime.
                let mut admission = WritePlan::new();
                admission
                    .reserve(id.id, gen_crypto::MAX_RECORD * 2)
                    .map_err(storage)?;
                for (physical, m) in index.blobs.iter().enumerate() {
                    if m.id != 0 && !m.sealed {
                        for part in 0..(m.maximum as usize).div_ceil(SEGMENT_BYTES) {
                            let object = self.object((1 + physical * PARTS + part) as u32)?.1;
                            admission
                                .reserve(object.id, gen_crypto::blob::ENVELOPE_BYTES)
                                .map_err(storage)?;
                        }
                    }
                }
                drop(
                    self.runtime
                        .store
                        .begin_bounded(admission)
                        .map_err(storage)?,
                );
            }
            let mut writes = Vec::new();
            if !collection {
                for part in 0..(maximum as usize).div_ceil(SEGMENT_BYTES) {
                    writes.push((self.object((1 + slot * PARTS + part) as u32)?.1, Vec::new()));
                }
            }
            let mut quota = QuotaChanges::none();
            if collection {
                let bytes = (maximum as usize).div_ceil(SEGMENT_BYTES)
                    * gen_crypto::blob::ENVELOPE_BYTES
                    + 65536;
                quota
                    .reserve
                    .push((self.quota_id(value, false)?, bytes as u64));
            }
            self.commit_quota(scope, id, &index, writes, &[], quota)?;
            Ok(BlobId(value))
        })();
        result.map_err(error)
    }
    fn append(&mut self, blob: BlobId, offset: u32, data: &[u8]) -> Result<(), Error> {
        let result = (|| {
            if data.is_empty() || data.len() > CHUNK_BYTES {
                return Err(AppError::Invalid);
            }
            let (scope, id, mut index) = self.index()?;
            let slot = index.find(blob)?;
            let mut m = index.blobs[slot];
            let end = (offset as usize)
                .checked_add(data.len())
                .ok_or(AppError::Capacity)?;
            if m.sealed || end > m.maximum as usize {
                return Err(AppError::Invalid);
            }
            if offset < m.length {
                if end > m.length as usize {
                    return Err(AppError::Invalid);
                }
                let mut scratch = Zeroizing::new(alloc::vec![0;data.len()]);
                self.range(scope, slot, &m, offset as usize, &mut scratch)?;
                return if scratch.as_slice() == data {
                    Ok(())
                } else {
                    Err(AppError::Invalid)
                };
            }
            if offset != m.length {
                return Err(AppError::Invalid);
            }
            let revision = self
                .runtime
                .store
                .generation()
                .checked_add(1)
                .ok_or(AppError::Capacity)?;
            let mut writes = Vec::new();
            let mut at = offset as usize;
            while at < end {
                let part = at / SEGMENT_BYTES;
                let mut clear = if !at.is_multiple_of(SEGMENT_BYTES) {
                    self.part(scope, slot, &m, part)?
                } else {
                    Zeroizing::new(Vec::new())
                };
                let n = (end - at).min(SEGMENT_BYTES - clear.len());
                clear.extend_from_slice(&data[at - offset as usize..at - offset as usize + n]);
                let context = SegmentContext {
                    scope,
                    blob: blob_key(m.id),
                    revision,
                    index: part as u32,
                    plaintext_length: clear.len() as u32,
                };
                let cipher = self
                    .runtime
                    .vault
                    .as_mut()
                    .ok_or(AppError::Locked)?
                    .encrypt_blob_segment(context, &clear)?;
                writes.push((self.part_object(slot, m.id, part)?, cipher));
                m.revisions[part] = revision;
                at += n;
            }
            m.length = end as u32;
            index.blobs[slot] = m;
            let mut quota = QuotaChanges::none();
            if self.collection()?.is_some() {
                quota.consume = Some(self.quota_id(blob.0, false)?);
            }
            self.commit_quota(scope, id, &index, writes, &[], quota)
        })();
        result.map_err(error)
    }
    fn seal(&mut self, blob: BlobId, length: u32, hash: [u8; 32]) -> Result<Blob, Error> {
        let result = (|| {
            let (scope, id, mut index) = self.index()?;
            let (slot, m) = self.manifest(&index, blob)?;
            if m.length != length {
                return Err(AppError::Invalid);
            }
            if m.sealed {
                return if m.hash == hash {
                    Ok(Blob {
                        id: blob,
                        length,
                        sha256: hash,
                    })
                } else {
                    Err(AppError::Invalid)
                };
            }
            let slot = slot.ok_or(AppError::Invalid)?;
            let mut hasher = Sha256::new();
            for part in 0..(length as usize).div_ceil(SEGMENT_BYTES) {
                hasher.update(&*self.part(scope, slot, &m, part)?);
                self.runtime.checkpoint()?;
            }
            let actual: [u8; 32] = hasher.finalize().into();
            if actual != hash {
                return Err(AppError::Authentication);
            }
            index.blobs[slot].sealed = true;
            index.blobs[slot].hash = hash;
            let mut quota = QuotaChanges::none();
            let mut writes = Vec::new();
            if self.collection()?.is_some() {
                quota.release.push(self.quota_id(blob.0, false)?);
                let (_, object) = self.archive_object(blob)?;
                let revision = self
                    .runtime
                    .store
                    .generation()
                    .checked_add(1)
                    .ok_or(AppError::Capacity)?;
                let cipher = self
                    .runtime
                    .vault
                    .as_mut()
                    .ok_or(AppError::Locked)?
                    .encrypt_scoped(
                        &scope,
                        &object.id.0,
                        revision,
                        &index.blobs[slot].encode_archive(),
                    )?;
                writes.push((object, cipher));
                index.blobs[slot] = Manifest::default();
            }
            self.commit_quota(scope, id, &index, writes, &[], quota)?;
            Ok(Blob {
                id: blob,
                length,
                sha256: hash,
            })
        })();
        result.map_err(error)
    }
    fn read(&mut self, blob: &Blob, offset: u32, output: &mut [u8]) -> Result<usize, Error> {
        if output.len() > CHUNK_BYTES {
            return Err(Error::Bounds);
        }
        output.fill(0);
        let result = (|| {
            let (scope, _, index) = self.index()?;
            let (slot, m) = self.manifest(&index, blob.id)?;
            if !m.sealed || m.length != blob.length || m.hash != blob.sha256 {
                return Err(AppError::Authentication);
            }
            self.range(scope, slot.unwrap_or(0), &m, offset as usize, output)
        })();
        if result.is_err() {
            output.fill(0);
        }
        result.map_err(error)
    }
    fn discard(&mut self, blob: BlobId) -> Result<(), Error> {
        let result = (|| {
            let (scope, id, mut index) = self.index()?;
            let (slot, m) = match self.manifest(&index, blob) {
                Ok(found) => found,
                Err(AppError::NotFound) if blob.0 != 0 && blob.0 < index.next => return Ok(()),
                Err(error) => return Err(error),
            };
            let mut remove = Vec::new();
            let collection = self.collection()?.is_some();
            let allocated = if collection { m.length } else { m.maximum };
            for part in 0..(allocated as usize).div_ceil(SEGMENT_BYTES) {
                remove.push(self.part_object(slot.unwrap_or(0), m.id, part)?);
            }
            if let Some(slot) = slot {
                index.blobs[slot] = Manifest::default();
            } else {
                remove.push(self.archive_object(blob)?.1);
            }
            let mut quota = QuotaChanges::none();
            if collection {
                quota.release.push(self.quota_id(blob.0, false)?);
            }
            self.commit_quota(scope, id, &index, Vec::new(), &remove, quota)
        })();
        result.map_err(error)
    }
    fn checkpoint(&mut self, operation: u64, revision: u64, data: &[u8]) -> Result<(), Error> {
        if self.collection().map_err(error)?.is_some() {
            return self.checkpoint_v2(operation, revision, data).map_err(error);
        }
        let result = (|| {
            if operation == 0 || revision == 0 || data.len() > CHECKPOINT_BYTES {
                return Err(AppError::Invalid);
            }
            let (scope, id, mut index) = self.index()?;
            let existing = index
                .checkpoints
                .iter()
                .position(|c| c.operation == operation);
            if existing.is_none() && operation < index.next_operation {
                return Err(AppError::StaleInstance);
            }
            let slot = existing
                .or_else(|| index.checkpoints.iter().position(|c| c.operation == 0))
                .ok_or(AppError::Capacity)?;
            let old = index.checkpoints[slot];
            // Compatibility for earlier callers which supplied their own ID:
            // advance the durable allocator, but never resurrect an old ID.
            if old.operation == 0 {
                if operation < index.next_operation {
                    return Err(AppError::StaleInstance);
                }
                index.next_operation = operation.checked_add(1).ok_or(AppError::Capacity)?;
            }
            if old.operation != 0 && revision <= old.revision {
                if revision == old.revision
                    && self
                        .checkpoint_record(operation)
                        .map_err(|_| AppError::Authentication)?
                        .1
                        .as_slice()
                        == data
                {
                    return Ok(());
                }
                return Err(AppError::StaleInstance);
            }
            let storage_revision = self
                .runtime
                .store
                .generation()
                .checked_add(1)
                .ok_or(AppError::Capacity)?;
            let (_, checkpoint) = self.object(200 + slot as u32)?;
            let cipher = self
                .runtime
                .vault
                .as_mut()
                .ok_or(AppError::Locked)?
                .encrypt_scoped(&scope, &checkpoint.id.0, storage_revision, data)?;
            index.checkpoints[slot] = Checkpoint {
                operation,
                revision,
                storage_revision,
            };
            let mut quota = QuotaChanges::none();
            if self.collection()?.is_some() {
                let claim = self.quota_id(operation, true)?;
                if self
                    .runtime
                    .store
                    .quota_remaining(claim)
                    .map_err(storage)?
                    .is_some()
                {
                    quota.consume = Some(claim);
                } else {
                    quota
                        .reserve
                        .push((claim, (gen_crypto::MAX_RECORD * 2 + 65536) as u64));
                }
            }
            self.commit_quota(
                scope,
                id,
                &index,
                alloc::vec![(checkpoint, cipher)],
                &[],
                quota,
            )
        })();
        result.map_err(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manifest_framing_revisions_identity_and_quota_are_validated_before_reads() {
        let mut index = Index {
            next: 8,
            ..Index::default()
        };
        index.blobs[2] = Manifest {
            id: 7,
            maximum: MAX_BLOB_BYTES as u32,
            length: 9000,
            ..Manifest::default()
        };
        index.blobs[2].revisions[0] = 3;
        index.blobs[2].revisions[1] = 4;
        let encoded = index.encode();
        assert_eq!(encoded.len(), INDEX_BYTES);
        assert_eq!(Index::decode(&encoded).unwrap().find(BlobId(7)), Ok(2));
        for size in [0, 8, 16, INDEX_BYTES - 1] {
            assert!(Index::decode(&encoded[..size]).is_err());
        }
        index.blobs[2].revisions[1] = 0;
        assert!(Index::decode(&index.encode()).is_err());
        index.blobs[2].revisions[1] = 4;
        index.blobs[2].revisions[2] = 4;
        assert!(Index::decode(&index.encode()).is_err());
        index.blobs[2].revisions[2] = 0;
        index.blobs[1] = index.blobs[2];
        assert!(Index::decode(&index.encode()).is_err());
        index.blobs[1] = Manifest::default();
        index.blobs[2].maximum = MAX_BLOB_BYTES as u32 + 1;
        assert!(Index::decode(&index.encode()).is_err());
    }
    #[test]
    fn legacy_blob_index_preserves_content_and_derives_a_safe_operation_watermark() {
        let mut index = Index {
            next: 5,
            next_operation: 43,
            ..Index::default()
        };
        index.blobs[0] = Manifest {
            id: 4,
            maximum: 100,
            length: 0,
            ..Manifest::default()
        };
        index.checkpoints[0] = Checkpoint {
            operation: 42,
            revision: 7,
            storage_revision: 12,
        };
        let mut legacy = index.encode();
        legacy[4] = 1;
        legacy.drain(16..24);
        assert_eq!(legacy.len(), LEGACY_INDEX_BYTES);
        let decoded = Index::decode(&legacy).unwrap();
        assert_eq!(decoded.next_operation, 43);
        assert_eq!(decoded.next, 5);
        assert_eq!(decoded.checkpoints[0].revision, 7);
        let current = Index::decode(&decoded.encode()).unwrap();
        assert_eq!(current.blobs[0].id, 4);
        assert_eq!(current.checkpoints[0].operation, 42);
        index.checkpoints[0].revision = 0;
        let mut legacy = index.encode();
        legacy[4] = 1;
        legacy.drain(16..24);
        assert!(
            Index::decode(&legacy).is_err(),
            "v1 never stored uncommitted reservations"
        );
        assert!(
            Index::decode(&index.encode()).is_ok(),
            "v2 records allocated checkpoint slots"
        );
    }
}
