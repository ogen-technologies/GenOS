//! Supervisor-owned, profile-bound cloud identity. No application ABI can read
//! this reserved object or acquire its signing key. No network runs here.
use super::*;
pub mod journal;
pub mod media;
mod pairing;
mod portable;
mod publishing;
mod records;
mod recovery;
mod trust;
pub use pairing::PairingAttempt;
pub use recovery::{RecoveryPublication, RecoveryStatus};

fn identity_id() -> gen_storage::ObjectId {
    gen_storage::ObjectId(gen_crypto::digest(b"ogen.cloud.profile-signing-key.v1"))
}
pub struct Identity {
    pub device: [u8; 32],
    pub public_key: Vec<u8>,
}
impl<D: BlockDevice> Runtime<D> {
    fn cloud_pin_scope(&mut self) -> Result<([u8; 32], gen_storage::ObjectId), AppError> {
        self.key()?;
        if !matches!(self.session, gen_system::account::Session::Account(_))
            || self.temporary_data()
        {
            return Err(AppError::AccountRequired);
        }
        let mut owner = [0; 32];
        owner[31] = 246;
        self.private_scope(AppId(owner), 0)
    }
    pub fn cloud_audit_pin(
        &mut self,
    ) -> Result<gen_app_contract::key_portfolio::AuditPin, AppError> {
        let (scope, id) = self.cloud_pin_scope()?;
        let record = match self.store.read(id) {
            Ok(record) => record,
            Err(gen_storage::StoreError::NotFound) => return Ok(Default::default()),
            Err(error) => {
                self.invalidate_private_state();
                return Err(storage(error));
            }
        };
        let result = self.vault.as_mut().ok_or(AppError::Locked)?.decrypt_scoped(
            &scope,
            &id.0,
            record.revision,
            &record.bytes,
        );
        self.checkpoint()?;
        let bytes = match result {
            Ok(bytes) => bytes,
            Err(error) => {
                self.invalidate_private_state();
                return Err(error);
            }
        };
        if bytes.len() != 52 || &bytes[..4] != b"OGAP" {
            self.invalidate_private_state();
            return Err(AppError::Invalid);
        }
        let sequence = u64::from_le_bytes(bytes[4..12].try_into().map_err(|_| AppError::Invalid)?);
        let revision = u64::from_le_bytes(bytes[12..20].try_into().map_err(|_| AppError::Invalid)?);
        let hash = bytes[20..52].try_into().map_err(|_| AppError::Invalid)?;
        Ok(gen_app_contract::key_portfolio::AuditPin {
            sequence,
            revision,
            hash,
        })
    }
    pub fn save_cloud_audit_pin(
        &mut self,
        pin: gen_app_contract::key_portfolio::AuditPin,
    ) -> Result<(), AppError> {
        let previous = self.cloud_audit_pin()?;
        if pin == previous {
            return Ok(());
        }
        if pin.sequence <= previous.sequence
            || pin.revision <= previous.revision
            || pin.hash == [0; 32]
        {
            return Err(AppError::StaleInstance);
        }
        let (scope, id) = self.cloud_pin_scope()?;
        let mut bytes = Zeroizing::new([0u8; 52]);
        bytes[..4].copy_from_slice(b"OGAP");
        bytes[4..12].copy_from_slice(&pin.sequence.to_le_bytes());
        bytes[12..20].copy_from_slice(&pin.revision.to_le_bytes());
        bytes[20..].copy_from_slice(&pin.hash);
        let revision = self
            .store
            .generation()
            .checked_add(1)
            .ok_or(AppError::Capacity)?;
        let cipher = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .encrypt_scoped(&scope, &id.0, revision, &bytes[..])?;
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
    /// Stage locally before any cloud submission. Reusing the exact key/version
    /// returns the same authenticated material instead of generating a second
    /// key after an ambiguous network outcome. No caller can read private bytes.
    pub fn create_portfolio_key(
        &mut self,
        id: [u8; 32],
        version: u16,
        algorithm: gen_app_contract::key_portfolio::Algorithm,
    ) -> Result<gen_crypto::PortfolioKey, AppError> {
        self.key()?;
        let gen_system::account::Session::Account(account) = self.session else {
            return Err(AppError::AccountRequired);
        };
        if self.temporary_data() {
            return Err(AppError::Unsupported);
        }
        if id == [0; 32] || !(1..=256).contains(&version) {
            return Err(AppError::Invalid);
        }
        let mut identity = Vec::from(b"ogen.cloud.portfolio.record.v1".as_slice());
        identity.extend_from_slice(&account.0);
        identity.extend_from_slice(&id);
        identity.extend_from_slice(&version.to_le_bytes());
        let object = gen_storage::ObjectId(gen_crypto::digest(&identity));
        match self.store.read(object) {
            Ok(record) => {
                let result = self
                    .vault
                    .as_mut()
                    .ok_or(AppError::Locked)?
                    .inspect_portfolio_key(
                        &account.0,
                        &id,
                        version,
                        algorithm,
                        Zeroizing::new(record.bytes),
                    );
                self.checkpoint()?;
                if result.is_err() {
                    self.invalidate_private_state();
                }
                return result;
            }
            Err(gen_storage::StoreError::NotFound) => {}
            Err(error) => {
                self.invalidate_private_state();
                return Err(storage(error));
            }
        }
        let key = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .create_portfolio_key(&account.0, &id, version, algorithm)?;
        self.checkpoint()?;
        let mut plan = gen_storage::WritePlan::new();
        plan.reserve(object, key.sealed.len()).map_err(storage)?;
        let result = (|| {
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            tx.put(object, &key.sealed).map_err(storage)?;
            tx.commit().map_err(storage)
        })();
        if result == Err(AppError::Storage) {
            self.invalidate_private_state();
        }
        result?;
        Ok(key)
    }
    fn cloud_sealed_identity(&mut self, create: bool) -> Result<Zeroizing<Vec<u8>>, AppError> {
        self.key()?;
        if self.temporary_data() {
            return Err(AppError::Unsupported);
        }
        let id = identity_id();
        match self.store.read(id) {
            Ok(record) => Ok(Zeroizing::new(record.bytes)),
            Err(gen_storage::StoreError::NotFound) if create => {
                let sealed = self
                    .vault
                    .as_mut()
                    .ok_or(AppError::Locked)?
                    .create_cloud_signing_key()?;
                self.checkpoint()?;
                let mut plan = gen_storage::WritePlan::new();
                plan.reserve(id, sealed.len()).map_err(storage)?;
                let result = (|| {
                    let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
                    tx.put(id, &sealed).map_err(storage)?;
                    tx.commit().map_err(storage)
                })();
                if result == Err(AppError::Storage) {
                    self.invalidate_private_state();
                }
                result?;
                Ok(sealed)
            }
            Err(error) => {
                let error = storage(error);
                if error == AppError::Storage {
                    self.invalidate_private_state();
                }
                Err(error)
            }
        }
    }
    /// The identity proves possession of a profile key, never hardware
    /// attestation, a physical serial number or access to the cloud account.
    pub fn cloud_identity(&mut self) -> Result<Identity, AppError> {
        let sealed = self.cloud_sealed_identity(true)?;
        let result = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .cloud_signing_public(&sealed);
        self.checkpoint()?;
        let public_key = result.inspect_err(|_| self.invalidate_private_state())?;
        Ok(Identity {
            device: gen_crypto::digest(&public_key),
            public_key,
        })
    }
    pub fn sign_cloud_authentication(
        &mut self,
        message: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let sealed = self.cloud_sealed_identity(false)?;
        let result = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .sign_cloud_authentication(&sealed, message);
        self.checkpoint()?;
        if result == Err(AppError::Authentication) {
            self.invalidate_private_state();
        }
        result
    }
    pub fn sign_cloud_device_approval(
        &mut self,
        message: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let sealed = self.cloud_sealed_identity(false)?;
        let result = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .sign_cloud_device_approval(&sealed, message);
        self.checkpoint()?;
        if result == Err(AppError::Authentication) {
            self.invalidate_private_state();
        }
        result
    }
}
