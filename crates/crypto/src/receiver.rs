//! Public-key receipt envelopes. Only the ML-KEM public key is needed while
//! locked; the private handle is restored transiently from the local vault.
use alloc::vec::Vec;
use gen_app_contract::AppError;
use gen_cypher::{
    SymmetricOptions,
    vault::{Handle, Usage, Vault},
};
use zeroize::Zeroizing;
pub const CLEAR_BYTES: usize = 2048;
pub const ENVELOPE_BYTES: usize = 8192;
pub const PUBLIC_BYTES: usize = 1184;
const KEM_BYTES: usize = 1088;
const HEADER: usize = 80;
pub struct ReceiverKey {
    pub public: Vec<u8>,
    pub sealed: Vec<u8>,
}
fn error<T>(value: Result<T, gen_cypher::vault::VaultError>) -> Result<T, AppError> {
    value.map_err(|_| AppError::Authentication)
}
fn context(scope: &[u8; 32], object: &[u8; 32], header: &[u8]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(176);
    aad.extend_from_slice(b"ogen.receipt.mlkem.xgen.v1");
    aad.extend_from_slice(scope);
    aad.extend_from_slice(object);
    aad.extend_from_slice(header);
    aad
}
pub fn seal(
    public: &[u8],
    scope: &[u8; 32],
    object: &[u8; 32],
    clear: &[u8],
) -> Result<Vec<u8>, AppError> {
    if public.len() != PUBLIC_BYTES || clear.len() > CLEAR_BYTES {
        return Err(AppError::Capacity);
    }
    let mut vault = Vault::default();
    let (kem, shared) = error(vault.encapsulate(public))?;
    let mut header = [0; HEADER];
    header[..8].copy_from_slice(b"OGSR\x01\0\0\0");
    header[8..40].copy_from_slice(scope);
    header[40..72].copy_from_slice(&crate::digest(public));
    header[72..76].copy_from_slice(&(clear.len() as u32).to_le_bytes());
    header[76..80].copy_from_slice(&(KEM_BYTES as u32).to_le_bytes());
    let aad = context(scope, object, &header);
    let key = error(vault.hkdf_sha3_512(&[shared], scope, &aad, Usage::XgenK512))?;
    let cipher = error(vault.xgen(key, SymmetricOptions::default()))?;
    let encrypted = cipher
        .encode(clear, Some(&aad))
        .map_err(|_| AppError::Authentication)?;
    let mut out = Vec::with_capacity(HEADER + kem.len() + encrypted.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&kem);
    out.extend_from_slice(&encrypted);
    if out.len() > ENVELOPE_BYTES {
        return Err(AppError::Capacity);
    }
    Ok(out)
}
pub(crate) fn open(
    vault: &mut Vault,
    private: Handle,
    scope: &[u8; 32],
    object: &[u8; 32],
    envelope: &[u8],
) -> Result<Zeroizing<Vec<u8>>, AppError> {
    if envelope.len() > ENVELOPE_BYTES
        || envelope.len() < HEADER + KEM_BYTES
        || envelope.get(..8) != Some(b"OGSR\x01\0\0\0")
        || envelope[8..40] != scope[..]
    {
        return Err(AppError::Invalid);
    }
    let length =
        u32::from_le_bytes(envelope[72..76].try_into().map_err(|_| AppError::Invalid)?) as usize;
    if length > CLEAR_BYTES || envelope[76..80] != (KEM_BYTES as u32).to_le_bytes() {
        return Err(AppError::Invalid);
    }
    let public = error(vault.public_key(private, Usage::MlKem768Private))?;
    if crate::digest(&public) != envelope[40..72] {
        return Err(AppError::Authentication);
    }
    let shared = error(vault.decapsulate(private, &envelope[HEADER..HEADER + KEM_BYTES]))?;
    let aad = context(scope, object, &envelope[..HEADER]);
    let result = (|| {
        let key = error(vault.hkdf_sha3_512(&[shared], scope, &aad, Usage::XgenK512))?;
        let cipher = error(vault.xgen(key, SymmetricOptions::default()));
        let _ = vault.destroy(key);
        let cipher = cipher?;
        if cipher.encoded_len(length).map_err(|_| AppError::Invalid)?
            != envelope.len() - HEADER - KEM_BYTES
        {
            return Err(AppError::Invalid);
        }
        let clear = Zeroizing::new(
            cipher
                .decode(&envelope[HEADER + KEM_BYTES..], Some(&aad))
                .map_err(|_| AppError::Authentication)?,
        );
        if clear.len() != length {
            return Err(AppError::Invalid);
        }
        Ok(clear)
    })();
    let _ = vault.destroy(shared);
    result
}

/// Authentication capability retained by the receipt writer after normal lock.
/// It holds only a dedicated MAC key, never a KEM or vault decryption key.
pub struct ReceiptWriter {
    vault: Vault,
    key: Handle,
}
impl ReceiptWriter {
    pub(crate) fn from_secret(secret: &mut [u8]) -> Result<Self, AppError> {
        let mut vault = Vault::default();
        let source = error(vault.import_secret(Usage::KdfSecret, secret))?;
        let key = error(vault.bind_usage(source, Usage::MacKey));
        let _ = vault.destroy(source);
        let key = key?;
        Ok(Self { vault, key })
    }
    fn auth_message(scope: &[u8; 32], object: &[u8; 32], envelope: &[u8]) -> Vec<u8> {
        let mut message = Vec::with_capacity(64 + envelope.len());
        message.extend_from_slice(scope);
        message.extend_from_slice(object);
        message.extend_from_slice(envelope);
        message
    }
    pub fn seal(
        &self,
        public: &[u8],
        scope: &[u8; 32],
        object: &[u8; 32],
        clear: &[u8],
    ) -> Result<Vec<u8>, AppError> {
        let envelope = seal(public, scope, object, clear)?;
        self.authenticate(scope, object, &envelope)
    }
    /// Adds a local write-authentication tag to an already sealed capsule or a
    /// bounded public receipt index. This capability cannot decrypt either.
    pub fn authenticate(
        &self,
        scope: &[u8; 32],
        object: &[u8; 32],
        body: &[u8],
    ) -> Result<Vec<u8>, AppError> {
        if body.len() > ENVELOPE_BYTES - 32 {
            return Err(AppError::Capacity);
        }
        let tag = error(self.vault.mac_tag(
            self.key,
            &Self::auth_message(scope, object, body),
            b"ogen.receipt.writer.v1",
            32,
        ))?;
        let mut envelope = Vec::with_capacity(body.len() + 32);
        envelope.extend_from_slice(body);
        envelope.extend_from_slice(&tag);
        if envelope.len() > ENVELOPE_BYTES {
            return Err(AppError::Capacity);
        }
        Ok(envelope)
    }
    pub fn verify<'a>(
        &self,
        scope: &[u8; 32],
        object: &[u8; 32],
        envelope: &'a [u8],
    ) -> Result<&'a [u8], AppError> {
        if envelope.len() > ENVELOPE_BYTES || envelope.len() < 32 {
            return Err(AppError::Invalid);
        }
        let (body, tag) = envelope.split_at(envelope.len() - 32);
        if !error(self.vault.verify_mac(
            self.key,
            &Self::auth_message(scope, object, body),
            b"ogen.receipt.writer.v1",
            tag,
        ))? {
            return Err(AppError::Authentication);
        }
        Ok(body)
    }
}
