//! Portable portfolio envelopes. Only authenticated ciphertext and public
//! manifests cross this boundary; key material never leaves vault handles.
use super::*;
use gen_app_contract::key_portfolio::Algorithm;

pub const PORTABLE_CONTEXT: &[u8] = b"ogen.cloud.portfolio.manifest.v2";
pub const PORTABLE_LIMIT: usize = 32768;
pub const RECIPIENT_LIMIT: usize = 16;
pub const KEM_PUBLIC_BYTES: usize = 1184;
const KEM_CIPHER_BYTES: usize = 1088;
const WRAPPED_DEK_BYTES: usize = 80;
const MAGIC: &[u8; 8] = b"OGPE\x02\0\0\0";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PortableDescriptor {
    pub account: [u8; 32],
    pub key: [u8; 32],
    pub material_version: u32,
    pub algorithm: Algorithm,
    pub fingerprint: [u8; 32],
}
impl PortableDescriptor {
    pub fn encode(self) -> Result<Vec<u8>, AppError> {
        if self.account == [0; 32]
            || self.key == [0; 32]
            || self.material_version == 0
            || self.fingerprint == [0; 32]
        {
            return Err(AppError::Invalid);
        }
        let mut out = Vec::with_capacity(112);
        out.extend_from_slice(b"OGPM\x02\0\0\0");
        out.extend_from_slice(&crate::CRYPTO_SUITE.to_be_bytes());
        out.push(algorithm_id(self.algorithm));
        out.push(0);
        out.extend_from_slice(&self.account);
        out.extend_from_slice(&self.key);
        out.extend_from_slice(&self.material_version.to_be_bytes());
        out.extend_from_slice(&self.fingerprint);
        Ok(out)
    }
}
fn algorithm_id(a: Algorithm) -> u8 {
    match a {
        Algorithm::MlKem768 => 1,
        Algorithm::MlDsa65 => 2,
        Algorithm::XgenK512 => 3,
    }
}
pub(super) fn usage(a: Algorithm) -> Usage {
    match a {
        Algorithm::MlKem768 => Usage::MlKem768Private,
        Algorithm::MlDsa65 => Usage::MlDsa65Private,
        Algorithm::XgenK512 => Usage::XgenK512,
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TransferPolicy {
    pub trusted_devices: bool,
    pub recovery: bool,
    pub encrypted_backup: bool,
    pub external_share: bool,
}
impl TransferPolicy {
    pub const OWNER_ONLY: Self = Self {
        trusted_devices: true,
        recovery: true,
        encrypted_backup: true,
        external_share: false,
    };
    pub fn bits(self) -> u8 {
        u8::from(self.trusted_devices)
            | (u8::from(self.recovery) << 1)
            | (u8::from(self.encrypted_backup) << 2)
            | (u8::from(self.external_share) << 3)
    }
    pub fn from_bits(bits: u8) -> Result<Self, AppError> {
        if bits & !15 != 0 {
            return Err(AppError::Invalid);
        }
        Ok(Self {
            trusted_devices: bits & 1 != 0,
            recovery: bits & 2 != 0,
            encrypted_backup: bits & 4 != 0,
            external_share: bits & 8 != 0,
        })
    }
}
pub struct RecipientPublic {
    pub id: [u8; 32],
    pub key_version: u32,
    pub public: Vec<u8>,
}
impl RecipientPublic {
    pub fn validate(&self) -> Result<(), AppError> {
        if self.id == [0; 32] || self.key_version == 0 || self.public.len() != KEM_PUBLIC_BYTES {
            return Err(AppError::Invalid);
        }
        crypto(Vault::validate_ml_kem_public_key(&self.public))
    }
}
pub struct RecipientWrap {
    pub id: [u8; 32],
    pub key_version: u32,
    pub public_digest: [u8; 32],
    pub kem: Vec<u8>,
    pub wrapped: Vec<u8>,
}
pub struct PortableEnvelope {
    pub descriptor: PortableDescriptor,
    pub envelope_revision: u32,
    pub policy: TransferPolicy,
    pub previous_manifest: [u8; 32],
    pub material: Vec<u8>,
    pub recipients: Vec<RecipientWrap>,
    pub signer: Vec<u8>,
    pub signature: Vec<u8>,
}
pub struct RewrapRequest<'a> {
    pub admitted_signer: &'a [u8],
    pub receiver_sealed: &'a [u8],
    pub recipient: [u8; 32],
    pub receiver_version: u32,
    pub signing: &'a [u8],
    pub recipients: &'a [RecipientPublic],
    pub policy: TransferPolicy,
}
pub(crate) struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl<'a> Cursor<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }
    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8], AppError> {
        let end = self.at.checked_add(n).ok_or(AppError::Invalid)?;
        let value = self.bytes.get(self.at..end).ok_or(AppError::Invalid)?;
        self.at = end;
        Ok(value)
    }
    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], AppError> {
        self.take(N)?.try_into().map_err(|_| AppError::Invalid)
    }
    pub(crate) fn u32(&mut self) -> Result<u32, AppError> {
        Ok(u32::from_be_bytes(self.array()?))
    }
    pub(crate) fn done(&self) -> bool {
        self.at == self.bytes.len()
    }
}
fn descriptor(c: &mut Cursor<'_>) -> Result<PortableDescriptor, AppError> {
    if c.take(8)? != b"OGPM\x02\0\0\0" || c.take(2)? != crate::CRYPTO_SUITE.to_be_bytes() {
        return Err(AppError::Unsupported);
    }
    let a = match c.take(1)?[0] {
        1 => Algorithm::MlKem768,
        2 => Algorithm::MlDsa65,
        3 => Algorithm::XgenK512,
        _ => return Err(AppError::Invalid),
    };
    if c.take(1)? != [0] {
        return Err(AppError::Invalid);
    }
    let value = PortableDescriptor {
        account: c.array()?,
        key: c.array()?,
        material_version: c.u32()?,
        algorithm: a,
        fingerprint: c.array()?,
    };
    value.encode()?;
    Ok(value)
}
impl PortableEnvelope {
    pub fn unsigned(&self) -> Result<Vec<u8>, AppError> {
        if self.envelope_revision == 0
            || self.recipients.is_empty()
            || self.recipients.len() > RECIPIENT_LIMIT
            || self.signer.len() != 1952
            || self.material.len() != 48 + usage(self.descriptor.algorithm).material_len()
            || !self.material.starts_with(b"GCSL")
        {
            return Err(AppError::Invalid);
        }
        let mut out = Vec::with_capacity(6000 + self.recipients.len() * 1236);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&self.descriptor.encode()?);
        out.extend_from_slice(&self.envelope_revision.to_be_bytes());
        out.push(self.policy.bits());
        out.extend_from_slice(&[0; 3]);
        out.extend_from_slice(&self.previous_manifest);
        out.extend_from_slice(&(self.material.len() as u32).to_be_bytes());
        out.extend_from_slice(&self.material);
        out.push(self.recipients.len() as u8);
        for (i, r) in self.recipients.iter().enumerate() {
            if r.id == [0; 32]
                || r.key_version == 0
                || r.public_digest == [0; 32]
                || r.kem.len() != KEM_CIPHER_BYTES
                || r.wrapped.len() != WRAPPED_DEK_BYTES
                || self.recipients[..i].iter().any(|p| p.id == r.id)
            {
                return Err(AppError::Invalid);
            }
            out.extend_from_slice(&r.id);
            out.extend_from_slice(&r.key_version.to_be_bytes());
            out.extend_from_slice(&r.public_digest);
            out.extend_from_slice(&r.kem);
            out.extend_from_slice(&r.wrapped);
        }
        out.extend_from_slice(&self.signer);
        if out.len() + 3309 > PORTABLE_LIMIT {
            return Err(AppError::Capacity);
        }
        Ok(out)
    }
    pub fn encode(&self) -> Result<Vec<u8>, AppError> {
        if self.signature.len() != 3309 {
            return Err(AppError::Invalid);
        }
        let mut out = self.unsigned()?;
        out.extend_from_slice(&self.signature);
        Ok(out)
    }
    pub fn digest(&self) -> Result<[u8; 32], AppError> {
        Ok(digest(&self.encode()?))
    }
    /// The caller supplies an already admitted signer, never a key learned only
    /// from this untrusted envelope. Membership/epoch approval is a service rule.
    pub fn verify(&self, admitted_signer: &[u8]) -> Result<(), AppError> {
        if admitted_signer != self.signer
            || !crypto(Vault::verify(
                admitted_signer,
                &self.unsigned()?,
                PORTABLE_CONTEXT,
                &self.signature,
            ))?
        {
            return Err(AppError::Authentication);
        }
        Ok(())
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.len() > PORTABLE_LIMIT {
            return Err(AppError::Capacity);
        }
        let mut c = Cursor::new(bytes);
        if c.take(8)? != MAGIC {
            return Err(AppError::Unsupported);
        }
        let descriptor = descriptor(&mut c)?;
        let envelope_revision = c.u32()?;
        let policy = TransferPolicy::from_bits(c.take(1)?[0])?;
        if c.take(3)? != [0; 3] {
            return Err(AppError::Invalid);
        }
        let previous_manifest = c.array()?;
        let length = c.u32()? as usize;
        if length > 112 {
            return Err(AppError::Invalid);
        }
        let material = c.take(length)?.to_vec();
        let count = c.take(1)?[0] as usize;
        if count == 0 || count > RECIPIENT_LIMIT {
            return Err(AppError::Invalid);
        }
        let mut recipients = Vec::with_capacity(count);
        for _ in 0..count {
            recipients.push(RecipientWrap {
                id: c.array()?,
                key_version: c.u32()?,
                public_digest: c.array()?,
                kem: c.take(KEM_CIPHER_BYTES)?.to_vec(),
                wrapped: c.take(WRAPPED_DEK_BYTES)?.to_vec(),
            });
        }
        let signer = c.take(1952)?.to_vec();
        let signature = c.take(3309)?.to_vec();
        if !c.done() {
            return Err(AppError::Invalid);
        }
        let value = Self {
            descriptor,
            envelope_revision,
            policy,
            previous_manifest,
            material,
            recipients,
            signer,
            signature,
        };
        value.unsigned()?;
        Ok(value)
    }
    fn wrap_aad(
        &self,
        id: &[u8; 32],
        key_version: u32,
        public_digest: &[u8; 32],
    ) -> Result<Vec<u8>, AppError> {
        let mut out = Vec::from(b"ogen.cloud.portfolio.wrap.v2".as_slice());
        out.extend_from_slice(&self.descriptor.encode()?);
        out.extend_from_slice(&self.envelope_revision.to_be_bytes());
        out.push(self.policy.bits());
        out.extend_from_slice(&digest(&self.material));
        out.extend_from_slice(id);
        out.extend_from_slice(&key_version.to_be_bytes());
        out.extend_from_slice(public_digest);
        Ok(out)
    }
    pub(crate) fn wrap(
        &mut self,
        vault: &mut Vault,
        dek: Handle,
        recipients: &[RecipientPublic],
    ) -> Result<(), AppError> {
        if recipients.is_empty() || recipients.len() > RECIPIENT_LIMIT {
            return Err(AppError::Capacity);
        }
        for (i, r) in recipients.iter().enumerate() {
            r.validate()?;
            if recipients[..i].iter().any(|p| p.id == r.id) {
                return Err(AppError::Invalid);
            }
        }
        for r in recipients {
            let pd = digest(&r.public);
            let aad = self.wrap_aad(&r.id, r.key_version, &pd)?;
            let (kem, shared) = crypto(vault.encapsulate(&r.public))?;
            let result = (|| {
                let wrap = crypto(vault.hkdf_sha3_512(
                    &[shared],
                    &self.descriptor.account,
                    &aad,
                    Usage::SealingKey,
                ))?;
                let wrapped = crypto(vault.seal(dek, wrap, &aad));
                let _ = vault.destroy(wrap);
                Ok::<_, AppError>(RecipientWrap {
                    id: r.id,
                    key_version: r.key_version,
                    public_digest: pd,
                    kem,
                    wrapped: wrapped?,
                })
            })();
            let _ = vault.destroy(shared);
            self.recipients.push(result?);
        }
        Ok(())
    }
    pub(crate) fn open_dek(
        &self,
        vault: &mut Vault,
        private: Handle,
        id: [u8; 32],
        version: u32,
    ) -> Result<Handle, AppError> {
        let r = self
            .recipients
            .iter()
            .find(|r| r.id == id && r.key_version == version)
            .ok_or(AppError::Denied)?;
        if digest(&crypto(vault.public_key(private, Usage::MlKem768Private))?) != r.public_digest {
            return Err(AppError::Authentication);
        }
        let aad = self.wrap_aad(&id, version, &r.public_digest)?;
        let shared = crypto(vault.decapsulate(private, &r.kem))?;
        let result = (|| {
            let key = crypto(vault.hkdf_sha3_512(
                &[shared],
                &self.descriptor.account,
                &aad,
                Usage::SealingKey,
            ))?;
            let result = crypto(vault.unseal(&r.wrapped, key, &aad, Usage::SealingKey));
            let _ = vault.destroy(key);
            result
        })();
        let _ = vault.destroy(shared);
        result
    }
}
impl LocalVault {
    pub fn create_cloud_receiver(&mut self) -> Result<crate::receiver::ReceiverKey, AppError> {
        let key = crypto(self.vault.generate(Usage::MlKem768Private))?;
        let result = (|| {
            Ok(crate::receiver::ReceiverKey {
                public: crypto(self.vault.public_key(key, Usage::MlKem768Private))?,
                sealed: crypto(self.vault.seal(
                    key,
                    self.wrapping,
                    &aad(&self.profile, b"cloud.receiver.v2"),
                ))?,
            })
        })();
        let _ = self.vault.destroy(key);
        result
    }
    pub fn cloud_receiver_public(&mut self, sealed: &[u8]) -> Result<Vec<u8>, AppError> {
        let key = self.receiver_handle(sealed)?;
        let result = crypto(self.vault.public_key(key, Usage::MlKem768Private));
        let _ = self.vault.destroy(key);
        result
    }
    fn receiver_handle(&mut self, sealed: &[u8]) -> Result<Handle, AppError> {
        crypto(self.vault.unseal(
            sealed,
            self.wrapping,
            &aad(&self.profile, b"cloud.receiver.v2"),
            Usage::MlKem768Private,
        ))
    }
    pub(super) fn signing_handle(&mut self, sealed: &[u8]) -> Result<Handle, AppError> {
        crypto(self.vault.unseal(
            sealed,
            self.wrapping,
            &aad(&self.profile, b"cloud.identity.v1"),
            Usage::MlDsa65Private,
        ))
    }
    pub(super) fn portable_from_handle(
        &mut self,
        key: Handle,
        mut descriptor: PortableDescriptor,
        signing: &[u8],
        recipients: &[RecipientPublic],
        policy: TransferPolicy,
    ) -> Result<PortableEnvelope, AppError> {
        descriptor.fingerprint = self.portfolio_fingerprint(key, descriptor.algorithm)?;
        let dek = crypto(self.vault.generate(Usage::SealingKey))?;
        let result = (|| {
            let mut envelope = PortableEnvelope {
                descriptor,
                envelope_revision: 1,
                policy,
                previous_manifest: [0; 32],
                material: crypto(self.vault.seal(key, dek, &descriptor.encode()?))?,
                recipients: Vec::new(),
                signer: Vec::new(),
                signature: Vec::new(),
            };
            envelope.wrap(&mut self.vault, dek, recipients)?;
            let auth = self.signing_handle(signing)?;
            let result = (|| {
                envelope.signer = crypto(self.vault.public_key(auth, Usage::MlDsa65Private))?;
                envelope.signature = crypto(self.vault.sign(
                    auth,
                    &envelope.unsigned()?,
                    PORTABLE_CONTEXT,
                ))?;
                Ok(envelope)
            })();
            let _ = self.vault.destroy(auth);
            result
        })();
        let _ = self.vault.destroy(dek);
        result
    }
    pub fn create_portable_key(
        &mut self,
        descriptor: PortableDescriptor,
        signing: &[u8],
        recipients: &[RecipientPublic],
        policy: TransferPolicy,
    ) -> Result<PortableEnvelope, AppError> {
        let key = crypto(self.vault.generate(usage(descriptor.algorithm)))?;
        let result = self.portable_from_handle(key, descriptor, signing, recipients, policy);
        let _ = self.vault.destroy(key);
        result
    }
    pub fn import_portable_key(
        &mut self,
        envelope: &PortableEnvelope,
        admitted_signer: &[u8],
        receiver_sealed: &[u8],
        recipient: [u8; 32],
        receiver_version: u32,
    ) -> Result<PortfolioKey, AppError> {
        envelope.verify(admitted_signer)?;
        let private = self.receiver_handle(receiver_sealed)?;
        let result = (|| {
            let dek = envelope.open_dek(&mut self.vault, private, recipient, receiver_version)?;
            let key = crypto(self.vault.unseal(
                &envelope.material,
                dek,
                &envelope.descriptor.encode()?,
                usage(envelope.descriptor.algorithm),
            ));
            let _ = self.vault.destroy(dek);
            let key = key?;
            let result = (|| {
                let fingerprint = self.portfolio_fingerprint(key, envelope.descriptor.algorithm)?;
                if fingerprint != envelope.descriptor.fingerprint {
                    return Err(AppError::Authentication);
                }
                let version = u16::try_from(envelope.descriptor.material_version)
                    .map_err(|_| AppError::Capacity)?;
                Ok(PortfolioKey {
                    fingerprint,
                    sealed: Zeroizing::new(crypto(self.vault.seal(
                        key,
                        self.wrapping,
                        &self.portfolio_aad(
                            &envelope.descriptor.account,
                            &envelope.descriptor.key,
                            version,
                            envelope.descriptor.algorithm,
                        ),
                    ))?),
                })
            })();
            let _ = self.vault.destroy(key);
            result
        })();
        let _ = self.vault.destroy(private);
        result
    }
    pub fn rewrap_portable_key(
        &mut self,
        envelope: &PortableEnvelope,
        request: RewrapRequest<'_>,
    ) -> Result<PortableEnvelope, AppError> {
        let RewrapRequest {
            admitted_signer,
            receiver_sealed,
            recipient,
            receiver_version,
            signing,
            recipients,
            policy,
        } = request;
        envelope.verify(admitted_signer)?;
        let private = self.receiver_handle(receiver_sealed)?;
        let result = (|| {
            let dek = envelope.open_dek(&mut self.vault, private, recipient, receiver_version)?;
            let result = (|| {
                let mut next = PortableEnvelope {
                    descriptor: envelope.descriptor,
                    envelope_revision: envelope
                        .envelope_revision
                        .checked_add(1)
                        .ok_or(AppError::Capacity)?,
                    policy,
                    previous_manifest: envelope.digest()?,
                    material: envelope.material.clone(),
                    recipients: Vec::new(),
                    signer: Vec::new(),
                    signature: Vec::new(),
                };
                next.wrap(&mut self.vault, dek, recipients)?;
                let auth = self.signing_handle(signing)?;
                let result = (|| {
                    next.signer = crypto(self.vault.public_key(auth, Usage::MlDsa65Private))?;
                    next.signature =
                        crypto(self.vault.sign(auth, &next.unsigned()?, PORTABLE_CONTEXT))?;
                    Ok(next)
                })();
                let _ = self.vault.destroy(auth);
                result
            })();
            let _ = self.vault.destroy(dek);
            result
        })();
        let _ = self.vault.destroy(private);
        result
    }
    pub fn migrate_portfolio_key(
        &mut self,
        descriptor: PortableDescriptor,
        sealed: &[u8],
        signing: &[u8],
        recipients: &[RecipientPublic],
        policy: TransferPolicy,
    ) -> Result<PortableEnvelope, AppError> {
        let version = u16::try_from(descriptor.material_version).map_err(|_| AppError::Capacity)?;
        let key = crypto(self.vault.unseal(
            sealed,
            self.wrapping,
            &self.portfolio_aad(
                &descriptor.account,
                &descriptor.key,
                version,
                descriptor.algorithm,
            ),
            usage(descriptor.algorithm),
        ))?;
        let result = self.portable_from_handle(key, descriptor, signing, recipients, policy);
        let _ = self.vault.destroy(key);
        result
    }
}
