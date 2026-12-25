use crate::{digest, random};
use alloc::{vec, vec::Vec};
use argon2::{Algorithm, Argon2, Params, Version};
use gen_app_contract::{APP_CAPACITY, AppError, AppId};
use gen_cypher::{
    GenCypher, SymmetricOptions,
    vault::{Handle, Usage, Vault},
};
use gen_system::credential::Method;
use zeroize::{Zeroize, Zeroizing};
mod authoring;
mod cloud;
mod publishing;
pub use authoring::LocalAuthor;
pub use cloud::{CLOUD_AUTH_CONTEXT, CLOUD_DEVICE_CONTEXT, PortfolioKey};
mod portable;
pub use portable::{
    PORTABLE_CONTEXT, PORTABLE_LIMIT, PortableDescriptor, PortableEnvelope, RECIPIENT_LIMIT,
    RecipientPublic, RecipientWrap, RewrapRequest, TransferPolicy,
};
mod recovery;
pub use recovery::{
    RECOVERY_KIT_CONTEXT, RECOVERY_KIT_LIMIT, RECOVERY_PROOF_CONTEXT, RecoveryAccess, RecoveryKit,
    RecoverySecret,
};

pub const MAX_RECORD: usize = 16384;
pub const KDF_MEMORY_KIB: u32 = 32768;
const BOOT_MAGIC: &[u8; 8] = b"OGKV\x01\0\0\0";
const BOOT_MAGIC_V2: &[u8; 8] = b"OGKV\x02\0\0\0";
const BOOT_MAGIC_V3: &[u8; 8] = b"OGKV\x03\0\0\0";
const SEALED_ROOT: usize = 112;
pub const BOOT_HEADER_BYTES: usize = 8 + 16 + 16 + SEALED_ROOT * 2;
pub const BOOT_HEADER_V2_BYTES: usize = BOOT_HEADER_BYTES + 16;

#[derive(Clone, Eq, PartialEq)]
pub struct VaultHeader {
    pub profile: [u8; 16],
    salt: [u8; 16],
    password: [u8; SEALED_ROOT],
    recovery: [u8; SEALED_ROOT],
    pub method: Method,
    version: u8,
}
impl VaultHeader {
    /// Modern credentials require the encrypted installation record.
    pub fn requires_system_settings(&self) -> bool {
        self.version >= 2
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = vec![0; BOOT_HEADER_V2_BYTES];
        bytes[..8].copy_from_slice(BOOT_MAGIC_V3);
        bytes[8..24].copy_from_slice(&self.profile);
        bytes[24..40].copy_from_slice(&self.salt);
        bytes[40..152].copy_from_slice(&self.password);
        bytes[152..BOOT_HEADER_BYTES].copy_from_slice(&self.recovery);
        bytes[BOOT_HEADER_BYTES] = self.method as u8;
        bytes[BOOT_HEADER_BYTES + 1..BOOT_HEADER_BYTES + 3]
            .copy_from_slice(&crate::CRYPTO_SUITE.to_be_bytes());
        bytes
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.get(..8) == Some(BOOT_MAGIC) || bytes.get(..8) == Some(BOOT_MAGIC_V2) {
            return Err(AppError::Unsupported);
        }
        if bytes.len() != BOOT_HEADER_V2_BYTES
            || bytes.get(..8) != Some(BOOT_MAGIC_V3)
            || bytes[BOOT_HEADER_BYTES + 3..].iter().any(|b| *b != 0)
        {
            return Err(AppError::Invalid);
        }
        if bytes[BOOT_HEADER_BYTES + 1..BOOT_HEADER_BYTES + 3] != crate::CRYPTO_SUITE.to_be_bytes()
        {
            return Err(AppError::Unsupported);
        }
        Ok(Self {
            profile: bytes[8..24].try_into().map_err(|_| AppError::Invalid)?,
            salt: bytes[24..40].try_into().map_err(|_| AppError::Invalid)?,
            password: bytes[40..152].try_into().map_err(|_| AppError::Invalid)?,
            recovery: bytes[152..BOOT_HEADER_BYTES]
                .try_into()
                .map_err(|_| AppError::Invalid)?,
            method: Method::decode(bytes[BOOT_HEADER_BYTES]).map_err(|_| AppError::Invalid)?,
            version: 3,
        })
    }
}

pub struct RecoveryKey(Zeroizing<[u8; 32]>);
impl RecoveryKey {
    /// Explicit user presentation only. Never log this string.
    pub fn display_code(&self) -> Zeroizing<[u8; 72]> {
        let mut out = Zeroizing::new([0; 72]);
        let checksum = digest(self.0.as_ref());
        let hex = b"0123456789abcdef";
        for (i, byte) in self.0.iter().chain(checksum[..4].iter()).enumerate() {
            out[i * 2] = hex[(byte >> 4) as usize];
            out[i * 2 + 1] = hex[(byte & 15) as usize];
        }
        out
    }
    pub fn parse(input: &mut [u8]) -> Result<Self, AppError> {
        let result = (|| {
            if input.len() != 72 {
                return Err(AppError::Invalid);
            }
            let mut raw = Zeroizing::new([0u8; 36]);
            for (i, pair) in input.chunks_exact(2).enumerate() {
                let digit = |b: u8| match b {
                    b'0'..=b'9' => Ok(b - b'0'),
                    b'a'..=b'f' => Ok(b - b'a' + 10),
                    b'A'..=b'F' => Ok(b - b'A' + 10),
                    _ => Err(AppError::Invalid),
                };
                raw[i] = (digit(pair[0])? << 4) | digit(pair[1])?;
            }
            if digest(&raw[..32])[..4] != raw[32..] {
                return Err(AppError::Invalid);
            }
            let mut key = Zeroizing::new([0; 32]);
            key.copy_from_slice(&raw[..32]);
            Ok(Self(key))
        })();
        input.zeroize();
        result
    }
}
struct AppKey {
    owner: AppId,
    handle: Handle,
}
pub struct LocalVault {
    vault: Vault,
    root: Handle,
    wrapping: Handle,
    metadata: Handle,
    profile: [u8; 16],
    record_limit: usize,
    keys: [Option<AppKey>; APP_CAPACITY],
}

fn crypto<T>(result: Result<T, gen_cypher::vault::VaultError>) -> Result<T, AppError> {
    result.map_err(|e| {
        if matches!(e, gen_cypher::vault::VaultError::Limit) {
            AppError::Capacity
        } else {
            AppError::Authentication
        }
    })
}
fn cipher_error(e: gen_cypher::Error) -> AppError {
    if matches!(e, gen_cypher::Error::Limit(_)) {
        AppError::Capacity
    } else {
        AppError::Authentication
    }
}
fn aad(profile: &[u8; 16], purpose: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(32 + purpose.len());
    out.extend_from_slice(b"ogen.vault.v3\0");
    out.extend_from_slice(&crate::CRYPTO_SUITE.to_be_bytes());
    out.extend_from_slice(profile);
    out.extend_from_slice(purpose);
    out
}
fn password_key(password: &mut [u8], salt: &[u8; 16]) -> Result<Zeroizing<[u8; 32]>, AppError> {
    let result = (|| {
        if !(12..=128).contains(&password.len()) {
            return Err(AppError::Invalid);
        }
        let params = Params::new(KDF_MEMORY_KIB, 3, 1, Some(32)).map_err(|_| AppError::Invalid)?;
        let mut key = Zeroizing::new([0; 32]);
        let mut memory = vec![argon2::Block::default(); KDF_MEMORY_KIB as usize];
        let result = Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into_with_memory(password, salt, &mut *key, &mut memory);
        for block in &mut memory {
            block.zeroize();
        }
        result.map_err(|_| AppError::Authentication)?;
        Ok(key)
    })();
    password.zeroize();
    result
}
/// Method validation happens before any prehash. A short PIN is never passed
/// off as a high-entropy 32-byte password. Only the final chain is verified.
fn credential_key(
    input: &mut [u8],
    salt: &[u8; 16],
    method: Method,
    version: u8,
) -> Result<Zeroizing<[u8; 32]>, AppError> {
    if version != 3 {
        input.zeroize();
        return Err(AppError::Unsupported);
    }
    let result = (|| {
        method.validate(input).map_err(|_| AppError::Invalid)?;
        let mut canonical = Zeroizing::new(Vec::with_capacity(180));
        canonical.extend_from_slice(b"ogen.credential.v2\0");
        canonical.extend_from_slice(salt);
        canonical.push(method as u8);
        canonical.push(input.len() as u8);
        canonical.extend_from_slice(input);
        let mut material = Zeroizing::new(digest(&canonical));
        password_key(&mut *material, salt)
    })();
    input.zeroize();
    result
}
fn credential_aad(profile: &[u8; 16], version: u8, method: Method) -> Vec<u8> {
    let mut value = aad(
        profile,
        if version == 1 {
            b"password"
        } else {
            b"credential.v2"
        },
    );
    if version >= 2 {
        value.push(method as u8);
    }
    value
}
impl LocalVault {
    pub fn create_receipt_receiver(
        &mut self,
        scope: &[u8; 32],
    ) -> Result<crate::receiver::ReceiverKey, AppError> {
        let private = crypto(self.vault.generate(Usage::MlKem768Private))?;
        let mut auth = aad(&self.profile, b"receipt-private.v1");
        auth.extend_from_slice(scope);
        let result = (|| {
            Ok(crate::receiver::ReceiverKey {
                public: crypto(self.vault.public_key(private, Usage::MlKem768Private))?,
                sealed: crypto(self.vault.seal(private, self.wrapping, &auth))?,
            })
        })();
        let _ = self.vault.destroy(private);
        result
    }
    pub fn receipt_public_key(
        &mut self,
        scope: &[u8; 32],
        sealed_private: &[u8],
    ) -> Result<Vec<u8>, AppError> {
        let mut auth = aad(&self.profile, b"receipt-private.v1");
        auth.extend_from_slice(scope);
        let private = crypto(self.vault.unseal(
            sealed_private,
            self.wrapping,
            &auth,
            Usage::MlKem768Private,
        ))?;
        let result = crypto(self.vault.public_key(private, Usage::MlKem768Private));
        let _ = self.vault.destroy(private);
        result
    }
    /// Dedicated write-authentication capability. HKDF separates it from all
    /// reading keys; KMAC PRF output is imported into an isolated MAC-only vault.
    /// The root from which it derives remains sealed by the credential vault.
    pub fn receipt_writer(
        &mut self,
        scope: &[u8; 32],
    ) -> Result<crate::receiver::ReceiptWriter, AppError> {
        let mut auth = aad(&self.profile, b"receipt-writer-key.v1");
        auth.extend_from_slice(scope);
        let key =
            crypto(
                self.vault
                    .hkdf_sha3_512(&[self.root], &self.profile, &auth, Usage::MacKey),
            )?;
        let secret = crypto(
            self.vault
                .mac_tag(key, &auth, b"ogen.receipt.writer.material.v1", 64),
        );
        let _ = self.vault.destroy(key);
        let mut secret = Zeroizing::new(secret?);
        crate::receiver::ReceiptWriter::from_secret(&mut secret)
    }
    pub fn open_receipt(
        &mut self,
        scope: &[u8; 32],
        object: &[u8; 32],
        sealed_private: &[u8],
        envelope: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        let writer = self.receipt_writer(scope)?;
        let envelope = writer.verify(scope, object, envelope)?;
        let mut auth = aad(&self.profile, b"receipt-private.v1");
        auth.extend_from_slice(scope);
        let private = crypto(self.vault.unseal(
            sealed_private,
            self.wrapping,
            &auth,
            Usage::MlKem768Private,
        ))?;
        let result = crate::receiver::open(&mut self.vault, private, scope, object, envelope);
        let _ = self.vault.destroy(private);
        result
    }
    pub(crate) fn scoped_cipher(&mut self, scope: &[u8; 32]) -> Result<GenCypher, AppError> {
        let mut context = aad(&self.profile, b"scoped-private.v1");
        context.extend_from_slice(scope);
        let handle = crypto(self.vault.hkdf_sha3_512(
            &[self.root],
            &self.profile,
            &context,
            Usage::XgenK512,
        ))?;
        let cipher = crypto(self.vault.xgen(handle, SymmetricOptions::default()));
        let _ = self.vault.destroy(handle);
        cipher
    }
    pub fn encrypt_scoped(
        &mut self,
        scope: &[u8; 32],
        object: &[u8; 32],
        revision: u64,
        clear: &[u8],
    ) -> Result<Vec<u8>, AppError> {
        if clear.len() > MAX_RECORD || revision == 0 {
            return Err(AppError::Capacity);
        }
        let cipher = self.scoped_cipher(scope)?;
        cipher
            .encode(
                clear,
                Some(&self.record_aad(Some(AppId(*scope)), object, revision)),
            )
            .map_err(cipher_error)
    }
    pub(crate) fn blob_aad(&self, context: crate::blob::SegmentContext) -> Vec<u8> {
        let mut value = aad(&self.profile, b"blob-segment.v1");
        value.extend_from_slice(&context.scope);
        value.extend_from_slice(&context.blob);
        value.extend_from_slice(&context.revision.to_le_bytes());
        value.extend_from_slice(&context.index.to_le_bytes());
        value.extend_from_slice(&context.plaintext_length.to_le_bytes());
        value
    }
    pub fn decrypt_scoped(
        &mut self,
        scope: &[u8; 32],
        object: &[u8; 32],
        revision: u64,
        encrypted: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        if encrypted.len() > self.record_ciphertext_limit()? || revision == 0 {
            return Err(AppError::Invalid);
        }
        let cipher = self.scoped_cipher(scope)?;
        let clear = Zeroizing::new(
            cipher
                .decode(
                    encrypted,
                    Some(&self.record_aad(Some(AppId(*scope)), object, revision)),
                )
                .map_err(cipher_error)?,
        );
        if clear.len() > MAX_RECORD {
            return Err(AppError::Capacity);
        }
        Ok(clear)
    }
    fn from_root(mut vault: Vault, root: Handle, profile: [u8; 16]) -> Result<Self, AppError> {
        let wrapping = crypto(vault.hkdf_sha3_512(
            &[root],
            &profile,
            b"ogen.vault.wrapping.v1",
            Usage::SealingKey,
        ))?;
        let metadata = crypto(vault.hkdf_sha3_512(
            &[root],
            &profile,
            b"ogen.vault.metadata.v1",
            Usage::XgenK512,
        ))?;
        // Fixed public framing bound, evaluated once per unlocked vault. Reads
        // reject oversized envelopes before constructing their actual cipher.
        let record_limit = crypto(vault.xgen(metadata, SymmetricOptions::default()))?
            .encoded_len(MAX_RECORD)
            .map_err(|_| AppError::Capacity)?;
        Ok(Self {
            vault,
            root,
            wrapping,
            metadata,
            profile,
            record_limit,
            keys: [const { None }; APP_CAPACITY],
        })
    }
    pub fn create(password: &mut [u8]) -> Result<(Self, VaultHeader, RecoveryKey), AppError> {
        // The outer owner wipes the supplied password even when entropy fails.
        let result = Self::create_inner(password, Method::Passphrase, 3);
        password.zeroize();
        result
    }
    pub fn create_with_method(
        method: Method,
        input: &mut [u8],
    ) -> Result<(Self, VaultHeader, RecoveryKey), AppError> {
        let result = Self::create_inner(input, method, 3);
        input.zeroize();
        result
    }
    fn create_inner(
        password: &mut [u8],
        method: Method,
        version: u8,
    ) -> Result<(Self, VaultHeader, RecoveryKey), AppError> {
        let mut profile = [0; 16];
        let mut salt = [0; 16];
        random(&mut profile)?;
        random(&mut salt)?;
        let key = credential_key(password, &salt, method, version)?;
        let mut recovery = RecoveryKey(Zeroizing::new([0; 32]));
        random(recovery.0.as_mut())?;
        let mut vault = Vault::default();
        let root = crypto(vault.generate(Usage::KdfSecret))?;
        let pass = crypto(vault.import_recovery_key(key.as_ref()))?;
        let recover = crypto(vault.import_recovery_key(recovery.0.as_ref()))?;
        let sealed = crypto(vault.seal(root, pass, &credential_aad(&profile, version, method)))?;
        let backup = crypto(vault.seal(root, recover, &aad(&profile, b"recovery")))?;
        crypto(vault.destroy(pass))?;
        crypto(vault.destroy(recover))?;
        let header = VaultHeader {
            profile,
            salt,
            password: sealed.try_into().map_err(|_| AppError::Invalid)?,
            recovery: backup.try_into().map_err(|_| AppError::Invalid)?,
            method,
            version,
        };
        Ok((Self::from_root(vault, root, profile)?, header, recovery))
    }
    pub fn unlock(header: &VaultHeader, password: &mut [u8]) -> Result<Self, AppError> {
        let key = credential_key(password, &header.salt, header.method, header.version)?;
        let mut vault = Vault::default();
        let pass = crypto(vault.import_recovery_key(key.as_ref()))?;
        let root = crypto(vault.unseal(
            &header.password,
            pass,
            &credential_aad(&header.profile, header.version, header.method),
            Usage::KdfSecret,
        ))?;
        crypto(vault.destroy(pass))?;
        Self::from_root(vault, root, header.profile)
    }
    pub fn recover(header: &VaultHeader, recovery: &RecoveryKey) -> Result<Self, AppError> {
        let mut vault = Vault::default();
        let key = crypto(vault.import_recovery_key(recovery.0.as_ref()))?;
        let root = crypto(vault.unseal(
            &header.recovery,
            key,
            &aad(&header.profile, b"recovery"),
            Usage::KdfSecret,
        ))?;
        crypto(vault.destroy(key))?;
        Self::from_root(vault, root, header.profile)
    }
    pub fn change_password(
        &mut self,
        previous: &VaultHeader,
        password: &mut [u8],
    ) -> Result<VaultHeader, AppError> {
        self.rewrap(previous, password, Method::Passphrase, 3)
    }
    pub fn change_credential(
        &mut self,
        previous: &VaultHeader,
        input: &mut [u8],
        method: Method,
    ) -> Result<VaultHeader, AppError> {
        self.rewrap(previous, input, method, 3)
    }
    fn rewrap(
        &mut self,
        previous: &VaultHeader,
        password: &mut [u8],
        method: Method,
        version: u8,
    ) -> Result<VaultHeader, AppError> {
        let result = (|| {
            if previous.profile != self.profile {
                return Err(AppError::Authentication);
            }
            let mut next = previous.clone();
            next.method = method;
            next.version = version;
            random(&mut next.salt)?;
            let key = credential_key(password, &next.salt, method, version)?;
            let handle = crypto(self.vault.import_recovery_key(key.as_ref()))?;
            let sealed = self.vault.seal(
                self.root,
                handle,
                &credential_aad(&self.profile, version, method),
            );
            let _ = self.vault.destroy(handle);
            next.password = crypto(sealed)?.try_into().map_err(|_| AppError::Invalid)?;
            Ok(next)
        })();
        password.zeroize();
        result
    }
    pub fn create_application_key(&mut self, owner: AppId) -> Result<Vec<u8>, AppError> {
        if self.keys.iter().flatten().any(|k| k.owner == owner) {
            return Err(AppError::Busy);
        }
        let slot = self
            .keys
            .iter()
            .position(Option::is_none)
            .ok_or(AppError::Capacity)?;
        let handle = crypto(self.vault.generate(Usage::XgenK512))?;
        let sealed = match crypto(self.vault.seal(handle, self.wrapping, &self.key_aad(owner))) {
            Ok(v) => v,
            Err(e) => {
                let _ = self.vault.destroy(handle);
                return Err(e);
            }
        };
        self.keys[slot] = Some(AppKey { owner, handle });
        Ok(sealed)
    }
    pub fn load_application_key(&mut self, owner: AppId, sealed: &[u8]) -> Result<(), AppError> {
        if self.keys.iter().flatten().any(|k| k.owner == owner) {
            return Err(AppError::Busy);
        }
        if sealed.len() != SEALED_ROOT {
            return Err(AppError::Invalid);
        }
        let slot = self
            .keys
            .iter()
            .position(Option::is_none)
            .ok_or(AppError::Capacity)?;
        let handle = crypto(self.vault.unseal(
            sealed,
            self.wrapping,
            &self.key_aad(owner),
            Usage::XgenK512,
        ))?;
        self.keys[slot] = Some(AppKey { owner, handle });
        Ok(())
    }
    fn key_aad(&self, owner: AppId) -> Vec<u8> {
        let mut bytes = aad(&self.profile, b"application-key");
        bytes.extend_from_slice(&owner.0);
        bytes
    }
    pub fn forget_application(&mut self, owner: AppId) {
        for key in &mut self.keys {
            if key.as_ref().is_some_and(|k| k.owner == owner)
                && let Some(k) = key.take()
            {
                let _ = self.vault.destroy(k.handle);
            }
        }
    }
    pub fn record_ciphertext_limit(&self) -> Result<usize, AppError> {
        Ok(self.record_limit)
    }
    fn cipher(&self, owner: Option<AppId>) -> Result<GenCypher, AppError> {
        let handle = if let Some(owner) = owner {
            self.keys
                .iter()
                .flatten()
                .find(|k| k.owner == owner)
                .map(|k| k.handle)
                .ok_or(AppError::Denied)?
        } else {
            self.metadata
        };
        crypto(self.vault.xgen(handle, SymmetricOptions::default()))
    }
    fn record_aad(&self, owner: Option<AppId>, object: &[u8; 32], revision: u64) -> Vec<u8> {
        let mut bytes = aad(
            &self.profile,
            if owner.is_some() {
                b"private-record"
            } else {
                b"system-record"
            },
        );
        bytes.extend_from_slice(&owner.map_or([0; 32], |a| a.0));
        bytes.extend_from_slice(object);
        bytes.extend_from_slice(&revision.to_le_bytes());
        bytes
    }
    pub fn encrypt_record(
        &self,
        owner: Option<AppId>,
        object: &[u8; 32],
        revision: u64,
        plaintext: &[u8],
    ) -> Result<Vec<u8>, AppError> {
        if plaintext.len() > MAX_RECORD || revision == 0 {
            return Err(AppError::Capacity);
        }
        self.cipher(owner)?
            .encode(plaintext, Some(&self.record_aad(owner, object, revision)))
            .map_err(cipher_error)
    }
    pub fn decrypt_record(
        &self,
        owner: Option<AppId>,
        object: &[u8; 32],
        revision: u64,
        ciphertext: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        if ciphertext.len() > self.record_ciphertext_limit()? || revision == 0 {
            return Err(AppError::Invalid);
        }
        let clear = Zeroizing::new(
            self.cipher(owner)?
                .decode(ciphertext, Some(&self.record_aad(owner, object, revision)))
                .map_err(cipher_error)?,
        );
        if clear.len() > MAX_RECORD {
            return Err(AppError::Capacity);
        }
        Ok(clear)
    }
}
