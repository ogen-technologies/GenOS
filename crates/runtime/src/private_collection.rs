//! Supervisor-owned encrypted collection members; never invoked from SVC or UI.
//! A batch owns at most eight clear records and one transient ciphertext at once.
use super::*;
use gen_storage::{
    ObjectId, WritePlan,
    collection::{CollectionId, CollectionInfo, Cursor, MAX_VALUE_BYTES, RecordInfo, RecordKey},
};
pub(super) const BATCH: usize = 8;
#[derive(Clone, Copy)]
pub(super) struct PrivateCollection {
    pub owner: AppId,
    pub slot: u32,
}
pub(super) enum Change<'a> {
    Put(RecordKey, &'a [u8]),
    Remove(RecordKey),
}
pub(super) struct Member {
    pub revision: u64,
    pub bytes: Zeroizing<Vec<u8>>,
}
fn aad(root: ObjectId, key: RecordKey) -> [u8; 32] {
    let mut input = Zeroizing::new([0u8; 48]);
    input[..32].copy_from_slice(&root.0);
    input[32..].copy_from_slice(&key.0);
    gen_crypto::digest(&input[..])
}
impl<D: BlockDevice> Runtime<D> {
    fn collection_scope(
        &mut self,
        collection: PrivateCollection,
    ) -> Result<([u8; 32], CollectionId), AppError> {
        self.key()?;
        if self.temporary_data() || self.store.version() != gen_storage::Version::V2 {
            return Err(AppError::Unsupported);
        }
        let (scope, root) = self.private_scope(collection.owner, collection.slot)?;
        Ok((scope, CollectionId(root)))
    }
    fn collection_result<T>(&mut self, result: Result<T, AppError>) -> Result<T, AppError> {
        if matches!(result, Err(AppError::Storage | AppError::Authentication)) {
            self.invalidate_private_state();
        }
        result
    }
    pub(super) fn private_collection_info(
        &mut self,
        collection: PrivateCollection,
    ) -> Result<CollectionInfo, AppError> {
        let result = (|| {
            let (_, root) = self.collection_scope(collection)?;
            let info = self.store.collection_info(root).map_err(storage)?;
            self.checkpoint()?;
            Ok(info)
        })();
        self.collection_result(result)
    }
    pub(super) fn private_collection_cursor_after(
        &mut self,
        collection: PrivateCollection,
        after: RecordKey,
    ) -> Result<Cursor, AppError> {
        let result = (|| {
            let (_, root) = self.collection_scope(collection)?;
            self.store
                .collection_cursor_after(root, after)
                .map_err(storage)
        })();
        self.collection_result(result)
    }
    pub(super) fn private_collection_scan(
        &mut self,
        collection: PrivateCollection,
        cursor: Option<Cursor>,
        output: &mut [RecordInfo],
    ) -> Result<(usize, Option<Cursor>), AppError> {
        if output.is_empty() || output.len() > BATCH {
            return Err(AppError::Capacity);
        }
        let result = (|| {
            let (_, root) = self.collection_scope(collection)?;
            let result = self
                .store
                .scan_collection(root, cursor, output)
                .map_err(storage)?;
            self.checkpoint()?;
            Ok(result)
        })();
        self.collection_result(result)
    }
    pub(super) fn private_collection_read(
        &mut self,
        collection: PrivateCollection,
        key: RecordKey,
    ) -> Result<Member, AppError> {
        let result = (|| {
            let (scope, root) = self.collection_scope(collection)?;
            let mut scratch = Zeroizing::new(Vec::new());
            scratch
                .try_reserve_exact(MAX_VALUE_BYTES)
                .map_err(|_| AppError::Capacity)?;
            scratch.resize(MAX_VALUE_BYTES, 0);
            let (revision, length) = self
                .store
                .read_member_into(root, key, &mut scratch)
                .map_err(storage)?;
            self.checkpoint()?;
            let bytes = self
                .vault
                .as_mut()
                .ok_or(AppError::Locked)?
                .decrypt_scoped(&scope, &aad(root.0, key), revision, &scratch[..length])?;
            self.checkpoint()?;
            Ok(Member { revision, bytes })
        })();
        self.collection_result(result)
    }
    pub(super) fn private_collection_write(
        &mut self,
        collection: PrivateCollection,
        changes: &[Change<'_>],
    ) -> Result<u64, AppError> {
        if changes.is_empty() || changes.len() > BATCH {
            return Err(AppError::Capacity);
        }
        let result = (|| {
            let (scope, root) = self.collection_scope(collection)?;
            let limit = self
                .vault
                .as_ref()
                .ok_or(AppError::Locked)?
                .record_ciphertext_limit()?;
            if limit > MAX_VALUE_BYTES {
                return Err(AppError::Capacity);
            }
            let mut plan = WritePlan::new();
            for change in changes {
                match change {
                    Change::Put(key, bytes) => {
                        if bytes.len() > gen_crypto::MAX_RECORD {
                            return Err(AppError::Capacity);
                        }
                        plan.reserve_member(root, *key, limit).map_err(storage)?;
                    }
                    Change::Remove(key) => plan.remove_member(root, *key).map_err(storage)?,
                }
            }
            let probe = self.operation_probe;
            let check = || {
                if probe.is_some_and(|probe| !probe()) {
                    Err(AppError::StaleInstance)
                } else {
                    Ok(())
                }
            };
            check()?;
            let vault = self.vault.as_mut().ok_or(AppError::Locked)?;
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            let revision = tx.revision();
            for change in changes {
                check()?;
                match change {
                    Change::Put(key, bytes) => {
                        let encrypted = Zeroizing::new(vault.encrypt_scoped(
                            &scope,
                            &aad(root.0, *key),
                            revision,
                            bytes,
                        )?);
                        check()?;
                        tx.put_member(root, *key, &encrypted).map_err(storage)?;
                    }
                    Change::Remove(key) => tx.remove_member(root, *key).map_err(storage)?,
                }
            }
            check()?;
            tx.commit().map_err(storage)?;
            Ok(revision)
        })();
        self.collection_result(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use gen_hal::services::{DeviceError, SECTOR_SIZE};
    struct Disk(Vec<[u8; SECTOR_SIZE]>);
    impl BlockDevice for Disk {
        fn sector_count(&self) -> u64 {
            self.0.len() as u64
        }
        fn read_sector(&mut self, n: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
            *out = *self.0.get(n as usize).ok_or(DeviceError::Bounds)?;
            Ok(())
        }
        fn write_sector(&mut self, n: u64, bytes: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
            *self.0.get_mut(n as usize).ok_or(DeviceError::Bounds)? = *bytes;
            Ok(())
        }
        fn flush(&mut self) -> Result<(), DeviceError> {
            Ok(())
        }
    }
    #[test]
    fn collection_members_bind_scope_key_and_revision_and_revoke_on_authentication_error() {
        let store = ObjectStore::format_v2(Disk(vec![[0; SECTOR_SIZE]; 16384])).unwrap();
        let mut runtime = Runtime::from_store(store, crate::ExecutionTarget::LEGACY).unwrap();
        let mut manager = ApplicationManager::new();
        runtime
            .provision(&mut manager, &mut b"private collection fixture".to_vec(), 0)
            .unwrap();
        let collection = PrivateCollection {
            owner: AppId::Messages,
            slot: 28,
        };
        let left = RecordKey([1; 16]);
        let right = RecordKey([2; 16]);
        runtime
            .private_collection_write(
                collection,
                &[
                    Change::Put(left, b"left private"),
                    Change::Put(right, b"right private"),
                ],
            )
            .unwrap();
        let left_value = runtime.private_collection_read(collection, left).unwrap();
        let right_value = runtime.private_collection_read(collection, right).unwrap();
        assert_eq!(&*left_value.bytes, b"left private");
        assert_eq!(&*right_value.bytes, b"right private");
        assert_eq!(
            left_value.revision, right_value.revision,
            "batch publication is atomic"
        );
        assert_eq!(
            runtime.private_collection_write(collection, &[]),
            Err(AppError::Capacity)
        );
        let nine: [Change<'_>; 9] =
            core::array::from_fn(|i| Change::Put(RecordKey([i as u8; 16]), b"x"));
        assert_eq!(
            runtime.private_collection_write(collection, &nine),
            Err(AppError::Capacity)
        );
        let other = PrivateCollection {
            owner: AppId::Contacts,
            slot: 28,
        };
        assert!(matches!(
            runtime.private_collection_read(other, left),
            Err(AppError::NotFound)
        ));
        // Produce an otherwise authentic member under the wrong selector. The
        // collection digest remains valid; only the scoped AEAD binding catches
        // this substitution, and failure must revoke all cached authority.
        let (scope, root) = runtime.collection_scope(collection).unwrap();
        let limit = runtime
            .vault
            .as_ref()
            .unwrap()
            .record_ciphertext_limit()
            .unwrap();
        let mut plan = WritePlan::new();
        plan.reserve_member(root, right, limit).unwrap();
        let mut tx = runtime.store.begin_bounded(plan).unwrap();
        let encrypted = Zeroizing::new(
            runtime
                .vault
                .as_mut()
                .unwrap()
                .encrypt_scoped(
                    &scope,
                    &aad(root.0, left),
                    tx.revision(),
                    b"substituted private",
                )
                .unwrap(),
        );
        tx.put_member(root, right, &encrypted).unwrap();
        tx.commit().unwrap();
        assert!(matches!(
            runtime.private_collection_read(collection, right),
            Err(AppError::Authentication)
        ));
        assert!(!runtime.unlocked());
        assert!(matches!(
            runtime.private_collection_read(collection, left),
            Err(AppError::Locked)
        ));
    }
}
