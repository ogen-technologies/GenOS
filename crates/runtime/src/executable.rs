//! Verification receipts for supervisor-owned resident images. A receipt is
//! never an access permission: fresh runtime, lifecycle and trust checks are
//! required on every use. No executable bytes or cryptographic keys are cached.
use super::{Runtime, persistence::package_id, storage};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use gen_app_contract::{AppError, AppId, AppInstanceId};
use gen_apps::ApplicationManager;
use gen_hal::services::BlockDevice;

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);
pub(super) fn next_session() -> Result<u64, AppError> {
    NEXT_SESSION
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        .map_err(|_| AppError::Capacity)
}

/// Issued only after complete package signature, manifest and ELF validation.
/// The supervisor must keep it with precisely the private image loaded from
/// the returned bytes, and discard it on eviction. No application receives it.
#[derive(Debug, Eq, PartialEq)]
pub struct ExecutableReceipt {
    session: u64,
    instance: AppInstanceId,
    id: AppId,
    artifact: [u8; 32],
    publisher: [u8; 32],
    object_revision: u64,
}
impl<D: BlockDevice> Runtime<D> {
    fn executable_identity(
        &self,
        manager: &ApplicationManager,
        instance: AppInstanceId,
    ) -> Result<ExecutableReceipt, AppError> {
        self.key()?;
        if manager.policy().locked() {
            return Err(AppError::Locked);
        }
        let record = manager.validate_instance(instance)?;
        if record.builtin || record.kind != gen_apps::ApplicationKind::Native {
            return Err(AppError::Unsupported);
        }
        if !self.execution_target.accepts(&record.manifest) {
            return Err(AppError::Unsupported);
        }
        if !self.publisher_trusted(record.publisher) {
            return Err(AppError::UntrustedPublisher);
        }
        Ok(ExecutableReceipt {
            session: self.execution_session,
            instance,
            id: record.id,
            artifact: record.artifact,
            publisher: record.publisher,
            object_revision: self
                .store
                .object_revision(package_id(record.id))
                .map_err(storage)?,
        })
    }
    /// Constant-space hot path: no payload read, allocation or signature work.
    /// Registry updates advance the instance generation; restoring a registry
    /// starts a new session, even when restored generation numbers repeat.
    pub fn resident_is_current(
        &self,
        manager: &ApplicationManager,
        instance: AppInstanceId,
        receipt: &ExecutableReceipt,
    ) -> Result<bool, AppError> {
        Ok(self.executable_identity(manager, instance)? == *receipt)
    }
    pub fn load_for_execution(
        &mut self,
        manager: &ApplicationManager,
        instance: AppInstanceId,
    ) -> Result<(ExecutableReceipt, Vec<u8>), AppError> {
        self.load_image_for_execution(manager, instance)
            .map(|(receipt, bytes, _)| (receipt, bytes))
    }
    pub fn load_image_for_execution(
        &mut self,
        manager: &ApplicationManager,
        instance: AppInstanceId,
    ) -> Result<(ExecutableReceipt, Vec<u8>, gen_app_contract::vector::Assets), AppError> {
        let receipt = self.executable_identity(manager, instance)?;
        let (revision, bytes, assets) = self.read_image(manager, receipt.id)?;
        if revision != receipt.object_revision
            || self.executable_identity(manager, instance)? != receipt
        {
            return Err(AppError::StaleInstance);
        }
        Ok((receipt, bytes, assets))
    }
}
