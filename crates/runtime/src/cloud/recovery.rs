//! Host-backed recovery ceremony. No filesystem/USB is assumed by the runtime.
//! Metadata says verified only after a receipt from a reopened independent kit.
use super::*;
use gen_crypto::{
    PortableEnvelope, RECOVERY_PROOF_CONTEXT, RecipientPublic, RecoveryAccess, RecoveryKit,
    RecoverySecret, Vault,
};
pub struct RecoveryStatus {
    pub kit_digest: [u8; 32],
    pub owner_anchor: [u8; 32],
    pub epoch: u32,
    pub verified: bool,
    pub server_disabled: bool,
}
pub struct RecoveryPublication {
    pub kit: Vec<u8>,
    pub message: Vec<u8>,
    pub signature: Vec<u8>,
    pub kit_digest: [u8; 32],
}
fn verification_message(kit: &RecoveryKit, nonce: [u8; 32]) -> Result<Vec<u8>, AppError> {
    let mut out = Vec::from(b"OGEN-CLOUD-RECOVERY-2\n".as_slice());
    out.extend_from_slice(kit.origin.as_bytes());
    out.extend_from_slice(b"\nverify-kit\n");
    out.extend_from_slice(&kit.account);
    out.extend_from_slice(&kit.epoch.to_be_bytes());
    out.extend_from_slice(&kit.digest()?);
    out.extend_from_slice(&nonce);
    Ok(out)
}
impl<D: BlockDevice> Runtime<D> {
    fn recovery_record(&mut self) -> Result<Option<(RecoveryKit, [u8; 32], bool)>, AppError> {
        let Some(bytes) = self.cloud_record(records::RECOVERY_SLOT, true)? else {
            return Ok(None);
        };
        if bytes.as_slice() == [0] {
            return Ok(None);
        }
        if bytes.len() < 37 || !matches!(&bytes[..4], b"OGCR" | b"OGC2") || bytes[4] > 3 {
            return Err(AppError::Storage);
        }
        let nonce = bytes[5..37].try_into().map_err(|_| AppError::Storage)?;
        let identity = self.cloud_identity()?;
        let (anchor, start) = if &bytes[..4] == b"OGC2" {
            (
                bytes
                    .get(37..69)
                    .ok_or(AppError::Storage)?
                    .try_into()
                    .map_err(|_| AppError::Storage)?,
                69,
            )
        } else {
            (gen_crypto::digest(&identity.public_key), 37)
        };
        let kit = RecoveryKit::decode(&bytes[start..])?;
        kit.verify(anchor, &kit.origin)?;
        let gen_system::account::Session::Account(account) = self.session else {
            return Err(AppError::AccountRequired);
        };
        if kit.account != account.0 {
            return Err(AppError::Authentication);
        }
        Ok(Some((kit, nonce, bytes[4] != 0)))
    }
    /// Called only after the supervisor verifies the recovery admission and a
    /// fresh proof-of-key login. Offline canary import never calls this method.
    pub fn adopt_cloud_recovery_kit(
        &mut self,
        bytes: &[u8],
        anchor: [u8; 32],
        origin: &str,
    ) -> Result<(), AppError> {
        let kit = RecoveryKit::decode(bytes)?;
        kit.verify(anchor, origin)?;
        let gen_system::account::Session::Account(account) = self.session else {
            return Err(AppError::AccountRequired);
        };
        if account.0 != kit.account {
            return Err(AppError::Authentication);
        }
        let mut nonce = [0; 32];
        gen_crypto::random(&mut nonce)?;
        let mut record = Zeroizing::new(Vec::from(b"OGC2\x02".as_slice()));
        record.extend_from_slice(&nonce);
        record.extend_from_slice(&anchor);
        record.extend_from_slice(bytes);
        self.save_cloud_record(records::RECOVERY_SLOT, true, &record)
    }
    pub fn prepare_cloud_recovery(&mut self, origin: &str) -> Result<RecoverySecret, AppError> {
        if self.recovery_record()?.is_some() {
            return Err(AppError::Busy);
        }
        let gen_system::account::Session::Account(account) = self.session else {
            return Err(AppError::AccountRequired);
        };
        let signing = self.cloud_sealed_identity(false)?;
        let pin = self.cloud_audit_pin()?;
        let (secret, kit) = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .create_recovery_kit(account.0, origin, 1, pin, &signing)?;
        self.checkpoint()?;
        let mut nonce = [0; 32];
        gen_crypto::random(&mut nonce)?;
        let mut bytes = Zeroizing::new(Vec::from(b"OGC2\0".as_slice()));
        bytes.extend_from_slice(&nonce);
        bytes.extend_from_slice(&gen_crypto::digest(&kit.owner));
        bytes.extend_from_slice(&kit.encode()?);
        self.save_cloud_record(records::RECOVERY_SLOT, true, &bytes)?;
        Ok(secret)
    }
    /// Explicitly discard a ceremony which never acquired an import proof or
    /// server publication. This is the recovery path when export failed before
    /// the separate secret file became durable; existing wallet keys are kept.
    pub fn abandon_unverified_cloud_recovery(
        &mut self,
        expected: [u8; 32],
    ) -> Result<(), AppError> {
        let (kit, _, verified) = self.recovery_record()?.ok_or(AppError::NotFound)?;
        if verified || kit.digest()? != expected {
            return Err(AppError::Denied);
        }
        self.save_cloud_record(records::RECOVERY_SLOT, true, &[0])
    }
    pub fn export_cloud_recovery_kit(&mut self) -> Result<Vec<u8>, AppError> {
        self.recovery_record()?
            .ok_or(AppError::NotFound)?
            .0
            .encode()
    }
    pub fn cloud_recovery_status(&mut self) -> Result<Option<RecoveryStatus>, AppError> {
        let disabled = self
            .cloud_record(records::RECOVERY_SLOT, true)?
            .as_ref()
            .is_some_and(|bytes| bytes.get(4) == Some(&3));
        self.recovery_record()?
            .map(|(kit, _, verified)| {
                Ok(RecoveryStatus {
                    kit_digest: kit.digest()?,
                    owner_anchor: gen_crypto::digest(&kit.owner),
                    epoch: kit.epoch,
                    verified,
                    server_disabled: disabled,
                })
            })
            .transpose()
    }
    /// Keep the kit exportable for the owner, but never add its retired
    /// recipient to another key after a confirmed server-side revocation.
    pub fn mark_cloud_recovery_revoked(&mut self, digest: [u8; 32]) -> Result<(), AppError> {
        let Some((kit, nonce, _)) = self.recovery_record()? else {
            return Ok(());
        };
        if kit.digest()? != digest {
            return Ok(());
        }
        let mut bytes = Zeroizing::new(Vec::from(b"OGC2\x03".as_slice()));
        bytes.extend_from_slice(&nonce);
        bytes.extend_from_slice(&gen_crypto::digest(&kit.owner));
        bytes.extend_from_slice(&kit.encode()?);
        self.save_cloud_record(records::RECOVERY_SLOT, true, &bytes)
    }
    pub fn recovery_verification_challenge(&mut self) -> Result<Vec<u8>, AppError> {
        let (kit, nonce, _) = self.recovery_record()?.ok_or(AppError::NotFound)?;
        verification_message(&kit, nonce)
    }
    pub fn confirm_recovery_verification(
        &mut self,
        kit_digest: [u8; 32],
        signature: &[u8],
    ) -> Result<(), AppError> {
        if self
            .cloud_recovery_status()?
            .is_some_and(|status| status.server_disabled)
        {
            return Err(AppError::Denied);
        }
        let (kit, nonce, _) = self.recovery_record()?.ok_or(AppError::NotFound)?;
        if kit.digest()? != kit_digest
            || !Vault::verify(
                &kit.authentication_public,
                &verification_message(&kit, nonce)?,
                RECOVERY_PROOF_CONTEXT,
                signature,
            )
            .map_err(|_| AppError::Authentication)?
        {
            return Err(AppError::Authentication);
        }
        let mut bytes = Zeroizing::new(Vec::from(b"OGC2\x01".as_slice()));
        bytes.extend_from_slice(&nonce);
        bytes.extend_from_slice(&gen_crypto::digest(&kit.owner));
        bytes.extend_from_slice(&kit.encode()?);
        self.save_cloud_record(records::RECOVERY_PROOF_SLOT, true, signature)?;
        self.save_cloud_record(records::RECOVERY_SLOT, true, &bytes)
    }
    pub fn cloud_recovery_publication(&mut self) -> Result<Option<RecoveryPublication>, AppError> {
        let raw = self.cloud_record(records::RECOVERY_SLOT, true)?;
        if raw.as_ref().is_none_or(|b| b.get(4) != Some(&1)) {
            return Ok(None);
        }
        let (kit, nonce, verified) = self.recovery_record()?.ok_or(AppError::NotFound)?;
        if !verified {
            return Ok(None);
        }
        let signature = self
            .cloud_record(records::RECOVERY_PROOF_SLOT, true)?
            .ok_or(AppError::Storage)?;
        let message = verification_message(&kit, nonce)?;
        if !Vault::verify(
            &kit.authentication_public,
            &message,
            RECOVERY_PROOF_CONTEXT,
            &signature,
        )
        .map_err(|_| AppError::Authentication)?
        {
            return Err(AppError::Authentication);
        }
        Ok(Some(RecoveryPublication {
            kit_digest: kit.digest()?,
            kit: kit.encode()?,
            message,
            signature: signature.to_vec(),
        }))
    }
    pub fn mark_cloud_recovery_published(&mut self, digest: [u8; 32]) -> Result<(), AppError> {
        if self
            .cloud_recovery_status()?
            .is_some_and(|status| status.server_disabled)
        {
            return Err(AppError::Denied);
        }
        let (kit, nonce, verified) = self.recovery_record()?.ok_or(AppError::NotFound)?;
        if !verified || kit.digest()? != digest {
            return Err(AppError::StaleInstance);
        }
        let mut bytes = Zeroizing::new(Vec::from(b"OGC2\x02".as_slice()));
        bytes.extend_from_slice(&nonce);
        bytes.extend_from_slice(&gen_crypto::digest(&kit.owner));
        bytes.extend_from_slice(&kit.encode()?);
        self.save_cloud_record(records::RECOVERY_SLOT, true, &bytes)
    }
    /// Import verification deliberately stays in the local profile: opening a
    /// kit is not server admission or an authenticated Cloud session.
    pub fn import_recovery_canary(
        &mut self,
        kit_bytes: &[u8],
        secret: &RecoverySecret,
        anchor: [u8; 32],
        origin: &str,
    ) -> Result<[u8; 32], AppError> {
        self.key()?;
        if self.temporary_data() {
            return Err(AppError::Unsupported);
        }
        let kit = RecoveryKit::decode(kit_bytes)?;
        let mut access = RecoveryAccess::open(&kit, secret, anchor, origin)?;
        let canary = PortableEnvelope::decode(&kit.canary)?;
        let identity = self.cloud_identity()?;
        let receiver = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .create_cloud_receiver()?;
        let transferred = access.transfer(
            &canary,
            &kit.owner,
            RecipientPublic {
                id: identity.device,
                key_version: 1,
                public: receiver.public,
            },
        )?;
        let imported = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .import_portable_key(
                &transferred,
                &kit.authentication_public,
                &receiver.sealed,
                identity.device,
                1,
            )?;
        let mut bytes = Zeroizing::new(Vec::from(b"OGCI\x01".as_slice()));
        bytes.extend_from_slice(&kit.account);
        bytes.extend_from_slice(&canary.descriptor.key);
        bytes.extend_from_slice(&imported.fingerprint);
        bytes.extend_from_slice(&imported.sealed);
        self.save_cloud_record(records::IMPORT_SLOT, false, &bytes)?;
        Ok(imported.fingerprint)
    }
    pub fn verify_imported_recovery_canary(&mut self) -> Result<[u8; 32], AppError> {
        let bytes = self
            .cloud_record(records::IMPORT_SLOT, false)?
            .ok_or(AppError::NotFound)?;
        if bytes.len() < 101 || &bytes[..5] != b"OGCI\x01" {
            return Err(AppError::Storage);
        }
        let account = bytes[5..37].try_into().map_err(|_| AppError::Storage)?;
        let id = bytes[37..69].try_into().map_err(|_| AppError::Storage)?;
        let expected: [u8; 32] = bytes[69..101].try_into().map_err(|_| AppError::Storage)?;
        let key = self
            .vault
            .as_mut()
            .ok_or(AppError::Locked)?
            .inspect_portfolio_key(
                &account,
                &id,
                1,
                gen_app_contract::key_portfolio::Algorithm::XgenK512,
                Zeroizing::new(bytes[101..].to_vec()),
            )?;
        if key.fingerprint != expected {
            return Err(AppError::Authentication);
        }
        Ok(expected)
    }
}
