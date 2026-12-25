//! Account-owned control records. This is service storage, never an application
//! slot or a drawing path. A failed commit invalidates the unlocked runtime.
use super::*;
pub(super) const JOURNAL_SLOT: u32 = 1;
pub(super) const RECOVERY_SLOT: u32 = 2;
pub(super) const IMPORT_SLOT: u32 = 3;
pub(super) const RECOVERY_PROOF_SLOT: u32 = 5;
pub(super) const PAIRING_SLOT: u32 = 6;
impl<D: BlockDevice> Runtime<D> {
    pub(super) fn cloud_record(
        &mut self,
        slot: u32,
        account_required: bool,
    ) -> Result<Option<Zeroizing<Vec<u8>>>, AppError> {
        self.key()?;
        if self.temporary_data()
            || account_required && !matches!(self.session, gen_system::account::Session::Account(_))
        {
            return Err(AppError::AccountRequired);
        }
        let mut owner = [0; 32];
        owner[31] = 246;
        let (scope, id) = self.private_scope(AppId(owner), slot)?;
        self.cloud_read_at(scope, id)
    }
    pub(super) fn cloud_read_at(
        &mut self,
        scope: [u8; 32],
        id: gen_storage::ObjectId,
    ) -> Result<Option<Zeroizing<Vec<u8>>>, AppError> {
        self.key()?;
        let record = match self.store.read(id) {
            Ok(r) => r,
            Err(StoreError::NotFound) => return Ok(None),
            Err(e) => {
                self.invalidate_private_state();
                return Err(storage(e));
            }
        };
        let result = self.vault.as_mut().ok_or(AppError::Locked)?.decrypt_scoped(
            &scope,
            &id.0,
            record.revision,
            &record.bytes,
        );
        self.checkpoint()?;
        if result.is_err() {
            self.invalidate_private_state();
        }
        result.map(Some)
    }
    pub(super) fn save_cloud_record(
        &mut self,
        slot: u32,
        account_required: bool,
        bytes: &[u8],
    ) -> Result<(), AppError> {
        self.key()?;
        if bytes.len() > gen_crypto::MAX_RECORD {
            return Err(AppError::Capacity);
        }
        if self.temporary_data()
            || account_required && !matches!(self.session, gen_system::account::Session::Account(_))
        {
            return Err(AppError::AccountRequired);
        }
        let mut owner = [0; 32];
        owner[31] = 246;
        let (scope, id) = self.private_scope(AppId(owner), slot)?;
        self.cloud_write_at(scope, id, bytes)
    }
    pub(super) fn cloud_write_at(
        &mut self,
        scope: [u8; 32],
        id: gen_storage::ObjectId,
        bytes: &[u8],
    ) -> Result<(), AppError> {
        self.key()?;
        if bytes.len() > gen_crypto::MAX_RECORD {
            return Err(AppError::Capacity);
        }
        let revision = self
            .store
            .generation()
            .checked_add(1)
            .ok_or(AppError::Capacity)?;
        let cipher = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .encrypt_scoped(&scope, &id.0, revision, bytes)?;
        self.checkpoint()?;
        let mut plan = gen_storage::WritePlan::new();
        plan.reserve(id, cipher.len()).map_err(storage)?;
        let result = (|| {
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            if tx.revision() != revision {
                return Err(AppError::StaleInstance);
            }
            tx.put(id, &cipher).map_err(storage)?;
            tx.commit().map_err(storage)
        })();
        if result == Err(AppError::Storage) {
            self.invalidate_private_state();
        }
        result
    }
}
