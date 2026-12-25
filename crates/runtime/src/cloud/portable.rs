//! Bounded retained portable objects, staged before an HTTP mutation. The
//! default writer includes its own receiver and an explicitly verified kit.
use super::*;
use gen_crypto::{PortableDescriptor, PortableEnvelope, RecipientPublic, TransferPolicy};
impl<D: BlockDevice> Runtime<D> {
    pub(super) fn stored_portfolio_key(
        &mut self,
        id: [u8; 32],
        version: u16,
    ) -> Result<([u8; 32], Zeroizing<Vec<u8>>), AppError> {
        self.key()?;
        let gen_system::account::Session::Account(account) = self.session else {
            return Err(AppError::AccountRequired);
        };
        if self.temporary_data() || id == [0; 32] || !(1..=256).contains(&version) {
            return Err(AppError::Invalid);
        }
        let mut identity = Vec::from(b"ogen.cloud.portfolio.record.v1".as_slice());
        identity.extend_from_slice(&account.0);
        identity.extend_from_slice(&id);
        identity.extend_from_slice(&version.to_le_bytes());
        let record = self
            .store
            .read(gen_storage::ObjectId(gen_crypto::digest(&identity)))
            .map_err(storage)?;
        Ok((account.0, Zeroizing::new(record.bytes)))
    }
    /// The envelope was admitted/generated earlier and is authenticated by the
    /// local scoped vault record. Do not replace this trust with a public key
    /// supplied by the server alongside a new ciphertext.
    pub fn local_portable_portfolio_key(
        &mut self,
        id: [u8; 32],
        material_version: u16,
    ) -> Result<PortableEnvelope, AppError> {
        let (scope, object, account) = self.portable_location(id, material_version)?;
        let bytes = self
            .cloud_read_at(scope, object)?
            .ok_or(AppError::NotFound)?;
        let envelope = PortableEnvelope::decode(&bytes)?;
        if envelope.descriptor.account != account
            || envelope.descriptor.key != id
            || envelope.descriptor.material_version != u32::from(material_version)
        {
            return Err(AppError::Authentication);
        }
        envelope.verify(&envelope.signer)?;
        Ok(envelope)
    }
    pub fn verify_portable_portfolio_key(
        &mut self,
        id: [u8; 32],
        version: u16,
        algorithm: gen_app_contract::key_portfolio::Algorithm,
    ) -> Result<[u8; 32], AppError> {
        let (_, _, account) = self.portable_location(id, version)?;
        let mut bytes = Vec::from(b"ogen.cloud.portfolio.record.v1".as_slice());
        bytes.extend_from_slice(&account);
        bytes.extend_from_slice(&id);
        bytes.extend_from_slice(&version.to_le_bytes());
        let record = self
            .store
            .read(gen_storage::ObjectId(gen_crypto::digest(&bytes)))
            .map_err(storage)?;
        let result = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .inspect_portfolio_key(
                &account,
                &id,
                version,
                algorithm,
                Zeroizing::new(record.bytes),
            );
        self.checkpoint()?;
        result.map(|key| key.fingerprint)
    }
    /// Service-owned import. The caller pins an already admitted public signer;
    /// both the material fingerprint and the local receiver are verified before
    /// any durable object is changed. No raw key bytes are returned.
    pub fn import_portable_portfolio_key(
        &mut self,
        envelope: &PortableEnvelope,
        signer: &[u8],
    ) -> Result<[u8; 32], AppError> {
        let version =
            u16::try_from(envelope.descriptor.material_version).map_err(|_| AppError::Capacity)?;
        let (scope, object, account) = self.portable_location(envelope.descriptor.key, version)?;
        if account != envelope.descriptor.account {
            return Err(AppError::Authentication);
        }
        if let Some(old) = self.cloud_read_at(scope, object)? {
            let old = PortableEnvelope::decode(&old)?;
            if old.envelope_revision > envelope.envelope_revision
                || old.descriptor.fingerprint != envelope.descriptor.fingerprint
            {
                return Err(AppError::StaleInstance);
            }
        }
        let receiver = self.cloud_receiver()?;
        let identity = self.cloud_identity()?;
        let local = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .import_portable_key(envelope, signer, &receiver.sealed, identity.device, 1)?;
        self.checkpoint()?;
        let mut bytes = Vec::from(b"ogen.cloud.portfolio.record.v1".as_slice());
        bytes.extend_from_slice(&account);
        bytes.extend_from_slice(&envelope.descriptor.key);
        bytes.extend_from_slice(&version.to_le_bytes());
        let material = gen_storage::ObjectId(gen_crypto::digest(&bytes));
        let revision = self
            .store
            .generation()
            .checked_add(1)
            .ok_or(AppError::Capacity)?;
        let encoded = envelope.encode()?;
        if encoded.len() > gen_crypto::MAX_RECORD {
            return Err(AppError::Capacity);
        }
        let cipher = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .encrypt_scoped(&scope, &object.0, revision, &encoded)?;
        self.checkpoint()?;
        let mut plan = gen_storage::WritePlan::new();
        plan.reserve(object, cipher.len()).map_err(storage)?;
        plan.reserve(material, local.sealed.len())
            .map_err(storage)?;
        let result = (|| {
            let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
            if tx.revision() != revision {
                return Err(AppError::StaleInstance);
            }
            tx.put(object, &cipher).map_err(storage)?;
            tx.put(material, &local.sealed).map_err(storage)?;
            tx.commit().map_err(storage)
        })();
        if result == Err(AppError::Storage) {
            self.invalidate_private_state();
        }
        result?;
        Ok(local.fingerprint)
    }
    pub fn rewrap_portable_portfolio_key(
        &mut self,
        envelope: &PortableEnvelope,
        signer: &[u8],
        recipients: &[RecipientPublic],
    ) -> Result<PortableEnvelope, AppError> {
        let gen_system::account::Session::Account(account) = self.session else {
            return Err(AppError::AccountRequired);
        };
        if envelope.descriptor.account != account.0 {
            return Err(AppError::Authentication);
        }
        let receiver = self.cloud_receiver()?;
        let identity = self.cloud_identity()?;
        let signing = self.cloud_sealed_identity(false)?;
        let result = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .rewrap_portable_key(
                envelope,
                gen_crypto::RewrapRequest {
                    admitted_signer: signer,
                    receiver_sealed: &receiver.sealed,
                    recipient: identity.device,
                    receiver_version: 1,
                    signing: &signing,
                    recipients,
                    policy: envelope.policy,
                },
            );
        self.checkpoint()?;
        result
    }
    pub fn cloud_receiver(&mut self) -> Result<gen_crypto::receiver::ReceiverKey, AppError> {
        self.key()?;
        if self.temporary_data() {
            return Err(AppError::Unsupported);
        }
        let id = gen_storage::ObjectId(gen_crypto::digest(b"ogen.cloud.profile-receiving-key.v2"));
        match self.store.read(id) {
            Ok(record) => {
                let public = self
                    .vault
                    .as_mut()
                    .ok_or(AppError::Locked)?
                    .cloud_receiver_public(&record.bytes)?;
                Ok(gen_crypto::receiver::ReceiverKey {
                    public,
                    sealed: record.bytes,
                })
            }
            Err(StoreError::NotFound) => {
                let receiver = self
                    .vault
                    .as_mut()
                    .ok_or(AppError::Locked)?
                    .create_cloud_receiver()?;
                self.checkpoint()?;
                let mut plan = gen_storage::WritePlan::new();
                plan.reserve(id, receiver.sealed.len()).map_err(storage)?;
                let result = (|| {
                    let mut tx = self.store.begin_bounded(plan).map_err(storage)?;
                    tx.put(id, &receiver.sealed).map_err(storage)?;
                    tx.commit().map_err(storage)
                })();
                if result == Err(AppError::Storage) {
                    self.invalidate_private_state();
                }
                result?;
                Ok(receiver)
            }
            Err(e) => {
                self.invalidate_private_state();
                Err(storage(e))
            }
        }
    }
    fn portable_location(
        &mut self,
        id: [u8; 32],
        material_version: u16,
    ) -> Result<([u8; 32], gen_storage::ObjectId, [u8; 32]), AppError> {
        self.key()?;
        let gen_system::account::Session::Account(account) = self.session else {
            return Err(AppError::AccountRequired);
        };
        if self.temporary_data() || id == [0; 32] || material_version == 0 || material_version > 256
        {
            return Err(AppError::Invalid);
        }
        let mut owner = [0; 32];
        owner[31] = 246;
        let (scope, _) = self.private_scope(AppId(owner), 4)?;
        let mut bytes = Vec::from(b"ogen.cloud.portable.local.v2".as_slice());
        bytes.extend_from_slice(&scope);
        bytes.extend_from_slice(&id);
        bytes.extend_from_slice(&material_version.to_be_bytes());
        Ok((
            scope,
            gen_storage::ObjectId(gen_crypto::digest(&bytes)),
            account.0,
        ))
    }
    pub fn create_portable_portfolio_key(
        &mut self,
        id: [u8; 32],
        material_version: u16,
        algorithm: gen_app_contract::key_portfolio::Algorithm,
    ) -> Result<Vec<u8>, AppError> {
        let (scope, object, account) = self.portable_location(id, material_version)?;
        let identity = self.cloud_identity()?;
        if let Some(bytes) = self.cloud_read_at(scope, object)? {
            let envelope = PortableEnvelope::decode(&bytes)?;
            envelope.verify(&identity.public_key)?;
            if envelope.descriptor.account != account
                || envelope.descriptor.key != id
                || envelope.descriptor.material_version != u32::from(material_version)
                || envelope.descriptor.algorithm != algorithm
            {
                return Err(AppError::Authentication);
            }
            return Ok(bytes.to_vec());
        }
        let receiver = self.cloud_receiver()?;
        let mut recipients = alloc::vec![RecipientPublic {
            id: identity.device,
            key_version: 1,
            public: receiver.public
        }];
        let mut policy = TransferPolicy::OWNER_ONLY;
        policy.recovery = false;
        if self
            .cloud_recovery_status()?
            .is_some_and(|state| state.verified && !state.server_disabled)
        {
            let kit = gen_crypto::RecoveryKit::decode(&self.export_cloud_recovery_kit()?)?;
            recipients.push(kit.recipient());
            policy.recovery = true;
        }
        let signing = self.cloud_sealed_identity(false)?;
        let envelope = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .create_portable_key(
                PortableDescriptor {
                    account,
                    key: id,
                    material_version: u32::from(material_version),
                    algorithm,
                    fingerprint: [1; 32],
                },
                &signing,
                &recipients,
                policy,
            )?;
        self.checkpoint()?;
        let bytes = envelope.encode()?;
        self.cloud_write_at(scope, object, &bytes)?;
        Ok(bytes)
    }
}
