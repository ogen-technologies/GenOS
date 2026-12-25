//! Owner-only recovery. The random personal secret is independent of every
//! local profile. The server stores only signed public anchors and GCSL blobs.
use super::portable::{
    Cursor, PortableDescriptor, PortableEnvelope, RecipientPublic, TransferPolicy,
};
use super::*;
use alloc::string::String;
use gen_app_contract::key_portfolio::{Algorithm, AuditPin};
pub const RECOVERY_KIT_LIMIT: usize = 16384;
pub const RECOVERY_KIT_CONTEXT: &[u8] = b"ogen.cloud.recovery.kit.v2";
pub const RECOVERY_PROOF_CONTEXT: &[u8] = b"ogen.cloud.recovery.proof.v2";
const MAGIC: &[u8; 8] = b"OGRK\x02\0\0\0";

pub struct RecoverySecret(RecoveryKey);
impl RecoverySecret {
    fn generate() -> Result<Self, AppError> {
        let mut raw = Zeroizing::new([0; 32]);
        random(raw.as_mut())?;
        Ok(Self(RecoveryKey(raw)))
    }
    pub fn display_code(&self) -> Zeroizing<[u8; 72]> {
        self.0.display_code()
    }
    pub fn parse(input: &mut [u8]) -> Result<Self, AppError> {
        RecoveryKey::parse(input).map(Self)
    }
}
pub struct RecoveryKit {
    pub origin: String,
    pub account: [u8; 32],
    pub epoch: u32,
    pub checkpoint: AuditPin,
    pub owner: Vec<u8>,
    pub authentication_public: Vec<u8>,
    pub receiving_public: Vec<u8>,
    pub authentication_capsule: Vec<u8>,
    pub receiving_capsule: Vec<u8>,
    pub canary: Vec<u8>,
    pub signature: Vec<u8>,
}
fn valid_origin(origin: &str) -> bool {
    origin.starts_with("https://")
        && origin.len() > 8
        && origin.len() <= 253
        && origin[8..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
}
impl RecoveryKit {
    fn wrapping_aad(&self) -> Vec<u8> {
        let mut aad = Vec::from(b"ogen.cloud.recovery.capsules.v2".as_slice());
        aad.extend_from_slice(&self.account);
        aad.extend_from_slice(&self.epoch.to_be_bytes());
        aad.extend_from_slice(&digest(self.origin.as_bytes()));
        aad.extend_from_slice(&digest(&self.authentication_public));
        aad.extend_from_slice(&digest(&self.receiving_public));
        aad
    }
    pub fn unsigned(&self) -> Result<Vec<u8>, AppError> {
        if !valid_origin(&self.origin)
            || self.account == [0; 32]
            || self.epoch == 0
            || self.owner.len() != 1952
            || self.authentication_public.len() != 1952
            || self.receiving_public.len() != 1184
            || self.authentication_capsule.len() != 80
            || self.receiving_capsule.len() != 112
            || self.canary.len() > 8192
        {
            return Err(AppError::Invalid);
        }
        crypto(Vault::validate_ml_kem_public_key(&self.receiving_public))?;
        if (self.checkpoint.sequence == 0) != (self.checkpoint.revision == 0)
            || (self.checkpoint.sequence == 0) != (self.checkpoint.hash == [0; 32])
        {
            return Err(AppError::Invalid);
        }
        let mut bytes = Vec::with_capacity(RECOVERY_KIT_LIMIT);
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&crate::CRYPTO_SUITE.to_be_bytes());
        bytes.extend_from_slice(&(self.origin.len() as u16).to_be_bytes());
        bytes.extend_from_slice(self.origin.as_bytes());
        bytes.extend_from_slice(&self.account);
        bytes.extend_from_slice(&self.epoch.to_be_bytes());
        bytes.extend_from_slice(&self.checkpoint.sequence.to_be_bytes());
        bytes.extend_from_slice(&self.checkpoint.revision.to_be_bytes());
        bytes.extend_from_slice(&self.checkpoint.hash);
        bytes.extend_from_slice(&self.owner);
        bytes.extend_from_slice(&self.authentication_public);
        bytes.extend_from_slice(&self.receiving_public);
        bytes.extend_from_slice(&self.authentication_capsule);
        bytes.extend_from_slice(&self.receiving_capsule);
        bytes.extend_from_slice(&(self.canary.len() as u32).to_be_bytes());
        bytes.extend_from_slice(&self.canary);
        if bytes.len() + 3309 > RECOVERY_KIT_LIMIT {
            return Err(AppError::Capacity);
        }
        Ok(bytes)
    }
    pub fn encode(&self) -> Result<Vec<u8>, AppError> {
        if self.signature.len() != 3309 {
            return Err(AppError::Invalid);
        }
        let mut bytes = self.unsigned()?;
        bytes.extend_from_slice(&self.signature);
        Ok(bytes)
    }
    pub fn digest(&self) -> Result<[u8; 32], AppError> {
        Ok(digest(&self.encode()?))
    }
    pub fn verify(&self, expected_anchor: [u8; 32], expected_origin: &str) -> Result<(), AppError> {
        if expected_anchor == [0; 32]
            || digest(&self.owner) != expected_anchor
            || self.origin != expected_origin
            || !crypto(Vault::verify(
                &self.owner,
                &self.unsigned()?,
                RECOVERY_KIT_CONTEXT,
                &self.signature,
            ))?
        {
            return Err(AppError::Authentication);
        }
        Ok(())
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.len() > RECOVERY_KIT_LIMIT {
            return Err(AppError::Capacity);
        }
        let mut c = Cursor::new(bytes);
        if c.take(8)? != MAGIC || c.take(2)? != crate::CRYPTO_SUITE.to_be_bytes() {
            return Err(AppError::Unsupported);
        }
        let n = u16::from_be_bytes(c.array()?) as usize;
        if n > 253 {
            return Err(AppError::Invalid);
        }
        let origin = String::from_utf8(c.take(n)?.to_vec()).map_err(|_| AppError::Invalid)?;
        let account = c.array()?;
        let epoch = c.u32()?;
        let checkpoint = AuditPin {
            sequence: u64::from_be_bytes(c.array()?),
            revision: u64::from_be_bytes(c.array()?),
            hash: c.array()?,
        };
        let owner = c.take(1952)?.to_vec();
        let authentication_public = c.take(1952)?.to_vec();
        let receiving_public = c.take(1184)?.to_vec();
        let authentication_capsule = c.take(80)?.to_vec();
        let receiving_capsule = c.take(112)?.to_vec();
        let n = c.u32()? as usize;
        if n > 8192 {
            return Err(AppError::Invalid);
        }
        let canary = c.take(n)?.to_vec();
        let signature = c.take(3309)?.to_vec();
        if !c.done() {
            return Err(AppError::Invalid);
        }
        let kit = Self {
            origin,
            account,
            epoch,
            checkpoint,
            owner,
            authentication_public,
            receiving_public,
            authentication_capsule,
            receiving_capsule,
            canary,
            signature,
        };
        kit.unsigned()?;
        Ok(kit)
    }
    pub fn recipient(&self) -> RecipientPublic {
        RecipientPublic {
            id: digest(&self.receiving_public),
            key_version: self.epoch,
            public: self.receiving_public.clone(),
        }
    }
}
/// A short-lived recovery service owner. Dropping it destroys all private
/// handles; it cannot return raw material or a general signing capability.
pub struct RecoveryAccess {
    vault: Vault,
    authentication: Handle,
    receiving: Handle,
    account: [u8; 32],
    epoch: u32,
    recipient: [u8; 32],
    origin: String,
}
impl RecoveryAccess {
    pub fn open(
        kit: &RecoveryKit,
        secret: &RecoverySecret,
        anchor: [u8; 32],
        origin: &str,
    ) -> Result<Self, AppError> {
        kit.verify(anchor, origin)?;
        let mut vault = Vault::default();
        let mut raw = Zeroizing::new(*secret.0.0);
        let source = crypto(vault.import_secret(Usage::KdfSecret32, raw.as_mut()))?;
        let wrap = crypto(vault.hkdf_sha3_512(
            &[source],
            &kit.account,
            &kit.wrapping_aad(),
            Usage::SealingKey,
        ))?;
        let _ = vault.destroy(source);
        let authentication = crypto(vault.unseal(
            &kit.authentication_capsule,
            wrap,
            &kit.wrapping_aad(),
            Usage::MlDsa65Private,
        ))?;
        let receiving = crypto(vault.unseal(
            &kit.receiving_capsule,
            wrap,
            &kit.wrapping_aad(),
            Usage::MlKem768Private,
        ))?;
        let _ = vault.destroy(wrap);
        if crypto(vault.public_key(authentication, Usage::MlDsa65Private))?
            != kit.authentication_public
            || crypto(vault.public_key(receiving, Usage::MlKem768Private))? != kit.receiving_public
        {
            return Err(AppError::Authentication);
        }
        let mut access = Self {
            vault,
            authentication,
            receiving,
            account: kit.account,
            epoch: kit.epoch,
            recipient: digest(&kit.receiving_public),
            origin: kit.origin.clone(),
        };
        let canary = PortableEnvelope::decode(&kit.canary)?;
        canary.verify(&kit.owner)?;
        if canary.descriptor.account != kit.account
            || canary.descriptor.algorithm != Algorithm::XgenK512
        {
            return Err(AppError::Authentication);
        }
        let dek = canary.open_dek(
            &mut access.vault,
            access.receiving,
            access.recipient,
            access.epoch,
        )?;
        let material = crypto(access.vault.unseal(
            &canary.material,
            dek,
            &canary.descriptor.encode()?,
            Usage::XgenK512,
        ))?;
        let _ = access.vault.destroy(dek);
        let actual = crypto(access.vault.quiet_fingerprint(material))?;
        let _ = access.vault.destroy(material);
        if actual != canary.descriptor.fingerprint {
            return Err(AppError::Authentication);
        }
        Ok(access)
    }
    pub fn authentication_public(&self) -> Result<Vec<u8>, AppError> {
        crypto(
            self.vault
                .public_key(self.authentication, Usage::MlDsa65Private),
        )
    }
    pub fn sign_challenge(&self, message: &[u8]) -> Result<Vec<u8>, AppError> {
        let prefix = alloc::format!("OGEN-CLOUD-RECOVERY-2\n{}\n", self.origin);
        if message.len() > 2048 || !message.starts_with(prefix.as_bytes()) {
            return Err(AppError::Invalid);
        }
        crypto(
            self.vault
                .sign(self.authentication, message, RECOVERY_PROOF_CONTEXT),
        )
    }
    /// Rewrap inside the recovery vault directly to a new admitted receiver.
    /// This is a ciphertext handoff, never a transfer of handles/raw bytes.
    pub fn transfer(
        &mut self,
        envelope: &PortableEnvelope,
        admitted_signer: &[u8],
        recipient: RecipientPublic,
    ) -> Result<PortableEnvelope, AppError> {
        envelope.verify(admitted_signer)?;
        if envelope.descriptor.account != self.account || !envelope.policy.recovery {
            return Err(AppError::Denied);
        }
        let dek = envelope.open_dek(&mut self.vault, self.receiving, self.recipient, self.epoch)?;
        let result = (|| {
            let mut next = PortableEnvelope {
                descriptor: envelope.descriptor,
                envelope_revision: envelope
                    .envelope_revision
                    .checked_add(1)
                    .ok_or(AppError::Capacity)?,
                policy: envelope.policy,
                previous_manifest: envelope.digest()?,
                material: envelope.material.clone(),
                recipients: Vec::new(),
                signer: self.authentication_public()?,
                signature: Vec::new(),
            };
            let recovery = RecipientPublic {
                id: self.recipient,
                key_version: self.epoch,
                public: crypto(
                    self.vault
                        .public_key(self.receiving, Usage::MlKem768Private),
                )?,
            };
            next.wrap(&mut self.vault, dek, &[recipient, recovery])?;
            next.signature = crypto(self.vault.sign(
                self.authentication,
                &next.unsigned()?,
                PORTABLE_CONTEXT,
            ))?;
            Ok(next)
        })();
        let _ = self.vault.destroy(dek);
        result
    }
}
impl LocalVault {
    pub fn create_recovery_kit(
        &mut self,
        account: [u8; 32],
        origin: &str,
        epoch: u32,
        checkpoint: AuditPin,
        signing: &[u8],
    ) -> Result<(RecoverySecret, RecoveryKit), AppError> {
        if account == [0; 32] || epoch == 0 || !valid_origin(origin) {
            return Err(AppError::Invalid);
        }
        let secret = RecoverySecret::generate()?;
        let authentication = crypto(self.vault.generate(Usage::MlDsa65Private))?;
        let receiving = crypto(self.vault.generate(Usage::MlKem768Private))?;
        let result = (|| {
            let auth = self.signing_handle(signing)?;
            let owner = crypto(self.vault.public_key(auth, Usage::MlDsa65Private));
            let _ = self.vault.destroy(auth);
            let owner = owner?;
            let mut kit = RecoveryKit {
                origin: String::from(origin),
                account,
                epoch,
                checkpoint,
                owner,
                authentication_public: crypto(
                    self.vault.public_key(authentication, Usage::MlDsa65Private),
                )?,
                receiving_public: crypto(self.vault.public_key(receiving, Usage::MlKem768Private))?,
                authentication_capsule: Vec::new(),
                receiving_capsule: Vec::new(),
                canary: Vec::new(),
                signature: Vec::new(),
            };
            let mut raw = Zeroizing::new(*secret.0.0);
            let source = crypto(self.vault.import_secret(Usage::KdfSecret32, raw.as_mut()))?;
            let wrap = crypto(self.vault.hkdf_sha3_512(
                &[source],
                &account,
                &kit.wrapping_aad(),
                Usage::SealingKey,
            ));
            let _ = self.vault.destroy(source);
            let wrap = wrap?;
            let sealed = (|| {
                kit.authentication_capsule =
                    crypto(self.vault.seal(authentication, wrap, &kit.wrapping_aad()))?;
                kit.receiving_capsule =
                    crypto(self.vault.seal(receiving, wrap, &kit.wrapping_aad()))?;
                Ok::<(), AppError>(())
            })();
            let _ = self.vault.destroy(wrap);
            sealed?;
            let mut id = [0; 32];
            random(&mut id)?;
            kit.canary = self
                .create_portable_key(
                    PortableDescriptor {
                        account,
                        key: id,
                        material_version: 1,
                        algorithm: Algorithm::XgenK512,
                        fingerprint: [1; 32],
                    },
                    signing,
                    &[kit.recipient()],
                    TransferPolicy::OWNER_ONLY,
                )?
                .encode()?;
            let auth = self.signing_handle(signing)?;
            let signature = crypto(
                self.vault
                    .sign(auth, &kit.unsigned()?, RECOVERY_KIT_CONTEXT),
            );
            let _ = self.vault.destroy(auth);
            kit.signature = signature?;
            Ok((secret, kit))
        })();
        let _ = self.vault.destroy(authentication);
        let _ = self.vault.destroy(receiving);
        result
    }
}
