//! Native v2 collection ownership. Active transfers are bounded separately from
//! retained immutable blobs and retired operation identities.
use super::*;
use gen_storage::collection::{Cursor as StorageCursor, RecordInfo};

#[derive(Clone, Copy)]
pub struct PageCursor {
    scope: [u8; 32],
    cursor: Option<StorageCursor>,
    legacy: usize,
    revision: u64,
    kind: u8,
}
impl<D: BlockDevice> PrivateBlobStore<'_, D> {
    pub(super) fn keyed_object(
        &mut self,
        kind: u8,
        value: u64,
    ) -> Result<([u8; 32], BlobObject), AppError> {
        if value == 0 {
            return Err(AppError::Invalid);
        }
        let (scope, _) = self.object(0)?;
        let mut key = [0; 16];
        key[0] = kind;
        key[1..9].copy_from_slice(&value.to_be_bytes());
        let mut material = [0; 64];
        material[..32].copy_from_slice(&scope);
        material[32..48].copy_from_slice(&key);
        material[48..].copy_from_slice(b"OGBL.manifest.v1");
        Ok((
            scope,
            BlobObject {
                id: ObjectId(gen_crypto::digest(&material)),
                key: RecordKey(key),
            },
        ))
    }
    pub(super) fn operation_record(
        &mut self,
        operation: u64,
    ) -> Result<(u64, Zeroizing<Vec<u8>>), AppError> {
        let (scope, object) = self.keyed_object(3, operation)?;
        let saved = self.read_object(object)?;
        let clear = self
            .runtime
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .decrypt_scoped(&scope, &object.id.0, saved.revision, &saved.bytes)?;
        if clear.len() < 16
            || &clear[..8] != b"OGCP\x01\0\0\0"
            || clear.len() > CHECKPOINT_BYTES + 16
        {
            return Err(AppError::Authentication);
        }
        let revision = u64::from_le_bytes(clear[8..16].try_into().map_err(|_| AppError::Invalid)?);
        if revision == 0 && clear.len() != 16 {
            return Err(AppError::Invalid);
        }
        Ok((revision, Zeroizing::new(clear[16..].to_vec())))
    }
    fn operation_cipher(
        &mut self,
        scope: [u8; 32],
        object: BlobObject,
        logical: u64,
        data: &[u8],
    ) -> Result<Vec<u8>, AppError> {
        let mut clear = Zeroizing::new(Vec::with_capacity(16 + data.len()));
        clear.extend_from_slice(b"OGCP\x01\0\0\0");
        clear.extend_from_slice(&logical.to_le_bytes());
        clear.extend_from_slice(data);
        let revision = self
            .runtime
            .store
            .generation()
            .checked_add(1)
            .ok_or(AppError::Capacity)?;
        self.runtime
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .encrypt_scoped(&scope, &object.id.0, revision, &clear)
    }
    pub(super) fn reserve_operations_v2<const N: usize>(&mut self) -> Result<[u64; N], AppError> {
        if N == 0 || N > 16 {
            return Err(AppError::Invalid);
        }
        let (scope, id, mut index) = self.index()?;
        let first = index.next_operation;
        index.next_operation = first.checked_add(N as u64).ok_or(AppError::Capacity)?;
        let allocated = core::array::from_fn(|i| first + i as u64);
        let mut writes = Vec::with_capacity(N);
        let mut quota = QuotaChanges::none();
        for operation in allocated {
            let (_, object) = self.keyed_object(3, operation)?;
            writes.push((object, self.operation_cipher(scope, object, 0, &[])?));
            quota.reserve.push((
                self.quota_id(operation, true)?,
                (gen_crypto::MAX_RECORD * 2 + 65536) as u64,
            ));
        }
        self.commit_quota(scope, id, &index, writes, &[], quota)?;
        Ok(allocated)
    }
    pub(super) fn checkpoint_v2(
        &mut self,
        operation: u64,
        revision: u64,
        data: &[u8],
    ) -> Result<(), AppError> {
        if operation == 0 || revision == 0 || data.len() > CHECKPOINT_BYTES {
            return Err(AppError::Invalid);
        }
        let (scope, id, index) = self.index()?;
        if operation >= index.next_operation {
            return Err(AppError::StaleInstance);
        }
        let (old, bytes) = self.operation_record(operation).map_err(|e| {
            if e == AppError::NotFound {
                AppError::StaleInstance
            } else {
                e
            }
        })?;
        if revision <= old {
            return if revision == old && bytes.as_slice() == data {
                Ok(())
            } else {
                Err(AppError::StaleInstance)
            };
        }
        let (_, object) = self.keyed_object(3, operation)?;
        let cipher = self.operation_cipher(scope, object, revision, data)?;
        let mut quota = QuotaChanges::none();
        quota.consume = Some(self.quota_id(operation, true)?);
        self.commit_quota(scope, id, &index, vec![(object, cipher)], &[], quota)
    }
    pub(super) fn retire_operation_v2(&mut self, operation: u64) -> Result<(), AppError> {
        let (scope, id, index) = self.index()?;
        if operation == 0 || operation >= index.next_operation {
            return Err(AppError::NotFound);
        }
        let (_, object) = self.keyed_object(3, operation)?;
        if !self.contains_object(object)? {
            return Ok(());
        }
        // Validate the authenticated protocol envelope before retiring it.
        self.operation_record(operation)?;
        let mut quota = QuotaChanges::none();
        quota.release.push(self.quota_id(operation, true)?);
        self.commit_quota(scope, id, &index, Vec::new(), &[object], quota)
    }
    /// Privileged inventory of retained checkpoints. Bounded by eight entries;
    /// no complete-history cache or application-visible keys are created.
    pub fn checkpoint_page(
        &mut self,
        cursor: Option<PageCursor>,
        output: &mut [Option<CheckpointSummary>],
    ) -> Result<(usize, Option<PageCursor>), Error> {
        if self.collection().map_err(error)?.is_none() {
            output.fill(None);
            if output.is_empty() || output.len() > 8 {
                return Err(Error::Bounds);
            }
            let (scope, _, index) = self.index().map_err(error)?;
            let revision = self.runtime.store.generation();
            let start = if let Some(c) = cursor {
                if c.scope != scope || c.revision != revision || c.kind != 3 || c.cursor.is_some() {
                    return Err(Error::Stale);
                }
                c.legacy
            } else {
                0
            };
            if start > CHECKPOINTS {
                return Err(Error::Invalid);
            }
            let mut used = 0;
            let mut position = start;
            while position < CHECKPOINTS && used < output.len() {
                let c = index.checkpoints[position];
                position += 1;
                if c.operation != 0 {
                    output[used] = Some(CheckpointSummary {
                        operation: c.operation,
                        revision: c.revision,
                    });
                    used += 1;
                }
            }
            let next = (position < CHECKPOINTS
                && index.checkpoints[position..]
                    .iter()
                    .any(|c| c.operation != 0))
            .then_some(PageCursor {
                scope,
                cursor: None,
                legacy: position,
                revision,
                kind: 3,
            });
            return Ok((used, next));
        }
        self.metadata_page(
            3,
            cursor,
            output.len(),
            |store, key| {
                let operation =
                    u64::from_be_bytes(key.0[1..9].try_into().map_err(|_| AppError::Invalid)?);
                let (revision, _) = store.operation_record(operation)?;
                Ok(CheckpointSummary {
                    operation,
                    revision,
                })
            },
            output,
        )
        .map_err(error)
    }
    pub fn archived_blob_page(
        &mut self,
        cursor: Option<PageCursor>,
        output: &mut [Option<BlobSummary>],
    ) -> Result<(usize, Option<PageCursor>), Error> {
        self.metadata_page(
            1,
            cursor,
            output.len(),
            |store, key| {
                let value =
                    u64::from_be_bytes(key.0[1..9].try_into().map_err(|_| AppError::Invalid)?);
                let (_, _, index) = store.index()?;
                let (_, m) = store.manifest(&index, BlobId(value))?;
                Ok(BlobSummary {
                    id: BlobId(value),
                    maximum: m.maximum,
                    length: m.length,
                    sealed: m.sealed,
                })
            },
            output,
        )
        .map_err(error)
    }
    fn metadata_page<T: Copy>(
        &mut self,
        kind: u8,
        cursor: Option<PageCursor>,
        limit: usize,
        mut project: impl FnMut(&mut Self, RecordKey) -> Result<T, AppError>,
        output: &mut [Option<T>],
    ) -> Result<(usize, Option<PageCursor>), AppError> {
        output.fill(None);
        if limit == 0 || limit > 8 {
            return Err(AppError::Invalid);
        }
        let (scope, _) = self.object(0)?;
        let collection = self.collection()?.ok_or(AppError::Unsupported)?;
        let cursor = if let Some(cursor) = cursor {
            if cursor.scope != scope || cursor.kind != kind {
                return Err(AppError::StaleInstance);
            }
            Some(cursor.cursor.ok_or(AppError::StaleInstance)?)
        } else {
            let mut after = [0xff; 16];
            after[0] = kind - 1;
            match self
                .runtime
                .store
                .collection_cursor_after(collection, RecordKey(after))
            {
                Ok(cursor) => Some(cursor),
                Err(StoreError::NotFound) => return Ok((0, None)),
                Err(e) => return Err(storage(e)),
            }
        };
        let mut metadata = [RecordInfo {
            key: RecordKey([0; 16]),
            revision: 0,
            length: 0,
        }; 8];
        let (count, next) = self
            .runtime
            .store
            .scan_collection(collection, cursor, &mut metadata[..limit])
            .map_err(storage)?;
        let mut used = 0;
        for entry in &metadata[..count] {
            if entry.key.0[0] != kind {
                return Ok((used, None));
            }
            output[used] = Some(project(self, entry.key)?);
            used += 1;
            self.runtime.checkpoint()?;
        }
        Ok((
            used,
            next.map(|cursor| PageCursor {
                scope,
                cursor: Some(cursor),
                legacy: 0,
                revision: 0,
                kind,
            }),
        ))
    }
}

impl<D: BlockDevice> PrivateBlobStore<'_, D> {
    /// Explicit logical migration after the owner has selected an OGSTv2
    /// destination. Validate old AEAD, copy ciphertext with original revisions,
    /// verify destination reads, then switch index/roots in one transaction.
    /// No caller invokes this automatically on mount or ordinary reads.
    pub fn migrate_to_collections(&mut self) -> Result<(), Error> {
        self.migrate_to_collections_inner().map_err(error)
    }
    fn migrate_to_collections_inner(&mut self) -> Result<(), AppError> {
        if self.runtime.store.version() != Version::V2 {
            return Err(AppError::Unsupported);
        }
        if self.collection()?.is_some() {
            return Ok(());
        }
        let (scope, index_object, mut index) = self.index()?;
        let (_, root) = self.runtime.private_scope(OWNER, u32::MAX)?;
        let collection = CollectionId(root);
        if self.runtime.store.contains(root) {
            return Err(AppError::Storage);
        }
        let revision = self
            .runtime
            .store
            .generation()
            .checked_add(1)
            .ok_or(AppError::Capacity)?;
        let mut copies = Vec::new();
        let mut writes = Vec::new();
        let mut removals = Vec::new();
        let mut quota = QuotaChanges::none();
        for slot in 0..BLOB_CAPACITY {
            let m = index.blobs[slot];
            if m.id == 0 {
                continue;
            }
            let used = (m.length as usize).div_ceil(SEGMENT_BYTES);
            let mut used_cipher = 0;
            for part in 0..(m.maximum as usize).div_ceil(SEGMENT_BYTES) {
                let (_, old) = self.object((1 + slot * PARTS + part) as u32)?;
                removals.push(old.id);
                if part < used {
                    // Verify the source AEAD before accepting a migrated manifest.
                    self.part(scope, slot, &m, part)?;
                    let length = self.runtime.store.object_length(old.id).map_err(storage)?;
                    if length > gen_crypto::blob::ENVELOPE_BYTES {
                        return Err(AppError::Authentication);
                    }
                    let mut key = [0; 16];
                    key[0] = 2;
                    key[1..9].copy_from_slice(&m.id.to_be_bytes());
                    key[12..16].copy_from_slice(&(part as u32).to_be_bytes());
                    copies.push((old.id, RecordKey(key), m.revisions[part], length));
                    used_cipher += length;
                }
                self.runtime.checkpoint()?;
            }
            if m.sealed {
                let (_, object) = self.archive_object(BlobId(m.id))?;
                let cipher = self
                    .runtime
                    .vault
                    .as_mut()
                    .ok_or(AppError::Locked)?
                    .encrypt_scoped(&scope, &object.id.0, revision, &m.encode_archive())?;
                writes.push((object, cipher));
                index.blobs[slot] = Manifest::default();
            } else {
                let maximum = (m.maximum as usize).div_ceil(SEGMENT_BYTES)
                    * gen_crypto::blob::ENVELOPE_BYTES
                    + 65536;
                quota.reserve.push((
                    self.quota_id(m.id, false)?,
                    maximum.saturating_sub(used_cipher) as u64,
                ));
            }
        }
        for slot in 0..CHECKPOINTS {
            let c = index.checkpoints[slot];
            if c.operation == 0 {
                continue;
            }
            let old = self.object(200 + slot as u32)?.1;
            let bytes = if c.revision == 0 {
                let old = self.runtime.store.read(old.id).map_err(storage)?;
                if !old.bytes.is_empty() || old.revision != c.storage_revision {
                    return Err(AppError::Authentication);
                }
                Zeroizing::new(Vec::new())
            } else {
                self.checkpoint_record(c.operation)
                    .map_err(|_| AppError::Authentication)?
                    .1
            };
            let (_, object) = self.keyed_object(3, c.operation)?;
            writes.push((
                object,
                self.operation_cipher(scope, object, c.revision, &bytes)?,
            ));
            removals.push(old.id);
            index.checkpoints[slot] = Checkpoint::default();
            quota.reserve.push((
                self.quota_id(c.operation, true)?,
                (gen_crypto::MAX_RECORD * 2 + 65536) as u64,
            ));
        }
        let cipher = self
            .runtime
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .encrypt_scoped(&scope, &index_object.id.0, revision, &index.encode())?;
        writes.push((index_object, cipher));
        removals.push(index_object.id);
        let mut plan = WritePlan::new();
        for (_, key, _, length) in &copies {
            plan.reserve_member(collection, *key, *length)
                .map_err(storage)?;
        }
        for (object, bytes) in &writes {
            plan.reserve_member(collection, object.key, bytes.len())
                .map_err(storage)?;
        }
        self.runtime.checkpoint()?;
        let probe = self.runtime.operation_probe;
        let result = (|| {
            let mut tx = self.runtime.store.begin_bounded(plan).map_err(storage)?;
            if tx.revision() != revision {
                return Err(AppError::StaleInstance);
            }
            // Retiring source entries in the unpublished snapshot frees live
            // accounting; committed source bytes remain readable until commit.
            for id in removals {
                tx.remove(id);
            }
            let mut scratch = vec![0; gen_storage::collection::MAX_VALUE_BYTES];
            for (old, key, logical, length) in copies {
                if probe.is_some_and(|p| !p()) {
                    return Err(AppError::StaleInstance);
                }
                let saved = tx.read_original(old).map_err(storage)?;
                if saved.revision != logical || saved.bytes.len() != length {
                    return Err(AppError::Authentication);
                }
                tx.import_member(collection, key, &saved.bytes, logical)
                    .map_err(storage)?;
                let (r, n) = tx
                    .read_staged_member_into(collection, key, &mut scratch)
                    .map_err(storage)?;
                if r != logical || scratch[..n] != saved.bytes {
                    return Err(AppError::Authentication);
                }
            }
            for (object, bytes) in writes {
                if probe.is_some_and(|p| !p()) {
                    return Err(AppError::StaleInstance);
                }
                tx.put_member(collection, object.key, &bytes)
                    .map_err(storage)?;
                let (r, n) = tx
                    .read_staged_member_into(collection, object.key, &mut scratch)
                    .map_err(storage)?;
                if r != revision || scratch[..n] != bytes {
                    return Err(AppError::Authentication);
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
}
