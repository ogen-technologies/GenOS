//! PQ extension 3 of JNI ABI 3. The vault lock covers input copies and output publication.
use super::{
    BridgeError, Env, EnvUnowned, GenCypher, JByteArray, JLongArray, JObject, JObjectArray, Mutex,
    MutexGuard, OnceLock, SanitizedErrorPolicy, SymmetricOptions, aad_bytes, insert_session, jint,
    jlong, optional_bytes, required_bytes,
};
use gen_cypher::vault::{
    self, Handle, KdfAlgorithm, KdfEncoding, KdfPart, KdfSalt, Usage, Vault, VaultError,
};
use jni::sys::jboolean;
use zeroize::Zeroizing;

static VAULT: OnceLock<Mutex<Vault>> = OnceLock::new();
fn lock_vault() -> Result<MutexGuard<'static, Vault>, BridgeError> {
    VAULT
        .get_or_init(|| Mutex::new(Vault::default()))
        .lock()
        .map_err(|_| BridgeError::Code("E_INTERNAL"))
}
impl From<VaultError> for BridgeError {
    fn from(error: VaultError) -> Self {
        Self::Code(match error {
            VaultError::InvalidArgument => "E_INVALID_ARGUMENT",
            VaultError::InvalidKey => "E_INVALID_KEY",
            VaultError::HandleClosed => "E_HANDLE_CLOSED",
            VaultError::HandleUsage => "E_HANDLE_USAGE",
            VaultError::Limit => "E_LIMIT",
            VaultError::Random => "E_RANDOM",
            VaultError::Authentication => "E_AUTHENTICATION",
            VaultError::Internal => "E_INTERNAL",
            VaultError::Crypto => "E_CRYPTO",
        })
    }
}
fn token(value: jlong) -> Result<Handle, BridgeError> {
    let value = u64::try_from(value).map_err(|_| BridgeError::Code("E_HANDLE_CLOSED"))?;
    Ok(Handle::from_id(value))
}
fn usage(value: jint) -> Result<Usage, BridgeError> {
    Ok(Usage::from_id(
        u8::try_from(value).map_err(|_| BridgeError::Code("E_INVALID_ARGUMENT"))?,
    )?)
}
fn id(handle: Handle) -> Result<jlong, BridgeError> {
    i64::try_from(handle.id()).map_err(|_| BridgeError::Code("E_INTERNAL"))
}

fn algorithm(value: jint) -> Result<KdfAlgorithm, BridgeError> {
    match value {
        1 => Ok(KdfAlgorithm::HkdfSha3_512),
        2 => Ok(KdfAlgorithm::Kmac256),
        3 => Ok(KdfAlgorithm::Blake3),
        _ => Err(BridgeError::Code("E_INVALID_ARGUMENT")),
    }
}

fn encoding(value: jint) -> Result<KdfEncoding, BridgeError> {
    match value {
        0 => Ok(KdfEncoding::Concat),
        1 => Ok(KdfEncoding::LengthPrefixedBe32),
        _ => Err(BridgeError::Code("E_INVALID_ARGUMENT")),
    }
}

struct NativeParts {
    ids: Vec<jlong>,
    public: Vec<Option<Zeroizing<Vec<u8>>>>,
}
impl NativeParts {
    fn borrowed(&self) -> Result<Vec<KdfPart<'_>>, BridgeError> {
        self.ids
            .iter()
            .zip(&self.public)
            .map(|(handle, bytes)| match bytes {
                Some(bytes) => Ok(KdfPart::Public(bytes)),
                None => Ok(KdfPart::Secret(token(*handle)?)),
            })
            .collect()
    }
}
fn read_parts(
    env: &mut Env<'_>,
    handles: &JLongArray<'_>,
    public_parts: &JObjectArray<'_, JByteArray<'_>>,
) -> Result<NativeParts, BridgeError> {
    if handles.is_null() || public_parts.is_null() {
        return Err(BridgeError::Code("E_INVALID_ARGUMENT"));
    }
    let length = handles.len(env)?;
    if length == 0 || length > vault::MAX_KDF_PARTS || public_parts.len(env)? != length {
        return Err(BridgeError::Code("E_LIMIT"));
    }
    let mut ids = vec![0; length];
    handles.get_region(env, 0, &mut ids)?;
    let mut public = Vec::with_capacity(length);
    let mut public_bytes = 0;
    for (index, handle) in ids.iter().enumerate() {
        let bytes = public_parts.get_element(env, index)?;
        if (*handle == 0) == bytes.is_null() {
            return Err(BridgeError::Code("E_INVALID_ARGUMENT"));
        }
        let bytes = optional_bytes(env, &bytes, vault::MAX_PUBLIC_INPUT - public_bytes)?;
        public_bytes += bytes.as_ref().map_or(0, |b| b.len());
        public.push(bytes);
    }
    Ok(NativeParts { ids, public })
}

fn kdf_salt(handle: jlong, public: &[u8]) -> Result<KdfSalt<'_>, BridgeError> {
    if handle == 0 {
        return Ok(KdfSalt::Public(public));
    }
    if !public.is_empty() {
        return Err(BridgeError::Code("E_INVALID_ARGUMENT"));
    }
    Ok(KdfSalt::Secret(token(handle)?))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeBindSecret<
    'a,
>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    source: jlong,
    kind: jint,
) -> jlong {
    unowned
        .with_env(|_| -> Result<_, BridgeError> {
            id(lock_vault()?.bind_usage(token(source)?, usage(kind)?)?)
        })
        .resolve::<SanitizedErrorPolicy>()
}

// Erase the caller's array without allocating a second input-sized buffer.
fn erase_array(env: &Env<'_>, bytes: &JByteArray<'_>) -> Result<(), BridgeError> {
    if !bytes.is_null() {
        let length = bytes.len(env)?;
        let zeros = [0_i8; 256];
        for start in (0..length).step_by(zeros.len()) {
            let count = (length - start).min(zeros.len());
            bytes.set_region(
                env,
                i32::try_from(start).map_err(|_| BridgeError::Code("E_LIMIT"))?,
                &zeros[..count],
            )?;
        }
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeImportSecret<
    'a,
>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    bytes: JByteArray<'a>,
    kind: jint,
) -> jlong {
    unowned
        .with_env(|env| -> Result<_, BridgeError> {
            // Wipe before parsing the usage or obtaining the vault lock, even if import will fail.
            let copied = required_bytes(env, &bytes, 64);
            erase_array(env, &bytes)?;
            let mut copied = copied?;
            id(lock_vault()?.import_secret(usage(kind)?, &mut copied)?)
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeDeriveComposed<
    'a,
>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    method: jint,
    framing: jint,
    handles: JLongArray<'a>,
    public_parts: JObjectArray<'a, JByteArray<'a>>,
    salt_handle: jlong,
    first: JByteArray<'a>,
    second: JByteArray<'a>,
    kind: jint,
) -> jlong {
    unowned
        .with_env(|env| -> Result<_, BridgeError> {
            let mut vault = lock_vault()?;
            let owned = read_parts(env, &handles, &public_parts)?;
            let parts = owned.borrowed()?;
            let first = required_bytes(env, &first, vault::MAX_PUBLIC_INPUT)?;
            let second = required_bytes(env, &second, vault::MAX_PUBLIC_INPUT)?;
            if salt_handle == 0 {
                id(vault.derive_composed(
                    algorithm(method)?,
                    &parts,
                    encoding(framing)?,
                    &first,
                    &second,
                    usage(kind)?,
                )?)
            } else {
                if method != 1 {
                    return Err(BridgeError::Code("E_INVALID_ARGUMENT"));
                }
                id(vault.hkdf_with_salt(
                    &parts,
                    encoding(framing)?,
                    kdf_salt(salt_handle, &first)?,
                    &second,
                    usage(kind)?,
                )?)
            }
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeHkdfPair<
    'a,
>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    framing: jint,
    handles: JLongArray<'a>,
    public_parts: JObjectArray<'a, JByteArray<'a>>,
    salt_handle: jlong,
    salt: JByteArray<'a>,
    info: JByteArray<'a>,
    first_usage: jint,
    second_usage: jint,
) -> JLongArray<'a> {
    unowned
        .with_env(|env| -> Result<_, BridgeError> {
            let mut vault = lock_vault()?;
            let owned = read_parts(env, &handles, &public_parts)?;
            let parts = owned.borrowed()?;
            let salt = required_bytes(env, &salt, vault::MAX_PUBLIC_INPUT)?;
            let info = required_bytes(env, &info, vault::MAX_PUBLIC_INPUT)?;
            let handles = vault.hkdf_pair(
                &parts,
                encoding(framing)?,
                kdf_salt(salt_handle, &salt)?,
                &info,
                [usage(first_usage)?, usage(second_usage)?],
            )?;
            let publish = (|| -> Result<_, BridgeError> {
                let array = env.new_long_array(2)?;
                array.set_region(env, 0, &[id(handles[0])?, id(handles[1])?])?;
                Ok(array)
            })();
            if publish.is_err() {
                for handle in handles {
                    let _ = vault.destroy(handle);
                }
            }
            publish
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeProtocolOutput<
    'a,
>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    operation: jint,
    handle: jlong,
    message: JByteArray<'a>,
    customization: JByteArray<'a>,
    length: jint,
) -> JByteArray<'a> {
    unowned
        .with_env(|env| -> Result<_, BridgeError> {
            let vault = lock_vault()?;
            let message = required_bytes(env, &message, vault::MAX_MESSAGE)?;
            let customization = required_bytes(env, &customization, vault::MAX_PUBLIC_INPUT)?;
            let output = match operation {
                1 => vault.mac_tag(
                    token(handle)?,
                    &message,
                    &customization,
                    usize::try_from(length).map_err(|_| BridgeError::Code("E_INVALID_ARGUMENT"))?,
                )?,
                2 if customization.is_empty() && length == 0 => vault
                    .quiet_pairing_sas(token(handle)?, &message)?
                    .into_bytes(),
                3 if customization.is_empty() && message.is_empty() && length == 0 => {
                    vault.quiet_fingerprint(token(handle)?)?
                }
                _ => return Err(BridgeError::Code("E_INVALID_ARGUMENT")),
            };
            Ok(env.byte_array_from_slice(&output)?)
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeVerifyMac<
    'a,
>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    handle: jlong,
    message: JByteArray<'a>,
    customization: JByteArray<'a>,
    tag: JByteArray<'a>,
) -> jboolean {
    unowned
        .with_env(|env| -> Result<_, BridgeError> {
            let vault = lock_vault()?;
            let message = required_bytes(env, &message, vault::MAX_MESSAGE)?;
            let customization = required_bytes(env, &customization, vault::MAX_PUBLIC_INPUT)?;
            let tag = required_bytes(env, &tag, 128)?;
            Ok(vault.verify_mac(token(handle)?, &message, &customization, &tag)?)
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeCapabilities<
    'a,
>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
) -> JLongArray<'a> {
    unowned
        .with_env(|env| -> Result<_, BridgeError> {
            let values: [i64; 17] = [
                3,
                i64::from(gen_cypher::VERSION),
                1184,
                1088,
                1952,
                3309,
                255,
                256,
                16_384,
                16,
                65_536,
                16_777_216,
                112,
                3,
                0x1fff,
                32,
                128,
            ];
            let out = env.new_long_array(values.len())?;
            out.set_region(env, 0, &values)?;
            Ok(out)
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeGenerateMaterial<
    'a,
>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    kind: jint,
) -> jlong {
    unowned
        .with_env(|_| -> Result<_, BridgeError> { id(lock_vault()?.generate(usage(kind)?)?) })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeDestroyMaterial<
    'a,
>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    handle: jlong,
) {
    unowned
        .with_env(|_| -> Result<_, BridgeError> { Ok(lock_vault()?.destroy(token(handle)?)?) })
        .resolve::<SanitizedErrorPolicy>();
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeImportRecoveryKey<
    'a,
>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    bytes: JByteArray<'a>,
) -> jlong {
    unowned
        .with_env(|env| -> Result<_, BridgeError> {
            let mut vault = lock_vault()?;
            let bytes = required_bytes(env, &bytes, 32)?;
            id(vault.import_recovery_key(&bytes)?)
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativePublicKey<
    'a,
>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    handle: jlong,
    kind: jint,
) -> JByteArray<'a> {
    unowned
        .with_env(|env| -> Result<_, BridgeError> {
            let vault = lock_vault()?;
            let public = vault.public_key(token(handle)?, usage(kind)?)?;
            Ok(env.byte_array_from_slice(&public)?)
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeValidateKemPublicKey<
    'a,
>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    public: JByteArray<'a>,
) {
    unowned
        .with_env(|env| -> Result<_, BridgeError> {
            let _vault = lock_vault()?;
            let public = required_bytes(env, &public, 1184)?;
            Ok(Vault::validate_ml_kem_public_key(&public)?)
        })
        .resolve::<SanitizedErrorPolicy>();
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeEncapsulate<
    'a,
>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    public: JByteArray<'a>,
) -> JByteArray<'a> {
    unowned
        .with_env(|env| -> Result<_, BridgeError> {
            let mut vault = lock_vault()?;
            let public = required_bytes(env, &public, 1184)?;
            let (ct, handle) = vault.encapsulate(&public)?;
            let mut response = Vec::with_capacity(1096);
            response.extend_from_slice(&handle.id().to_le_bytes());
            response.extend_from_slice(&ct);
            match env.byte_array_from_slice(&response) {
                Ok(array) => Ok(array),
                Err(error) => {
                    let _ = vault.destroy(handle);
                    Err(error.into())
                }
            }
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeDecapsulate<
    'a,
>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    handle: jlong,
    ct: JByteArray<'a>,
) -> jlong {
    unowned
        .with_env(|env| -> Result<_, BridgeError> {
            let mut vault = lock_vault()?;
            let ct = required_bytes(env, &ct, 1088)?;
            id(vault.decapsulate(token(handle)?, &ct)?)
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeSign<'a>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    handle: jlong,
    message: JByteArray<'a>,
    context: JByteArray<'a>,
) -> JByteArray<'a> {
    unowned
        .with_env(|env| -> Result<_, BridgeError> {
            let vault = lock_vault()?;
            let message = required_bytes(env, &message, vault::MAX_MESSAGE)?;
            let context = required_bytes(env, &context, 255)?;
            Ok(env.byte_array_from_slice(&vault.sign(token(handle)?, &message, &context)?)?)
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeVerify<'a>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    public: JByteArray<'a>,
    message: JByteArray<'a>,
    context: JByteArray<'a>,
    signature: JByteArray<'a>,
) -> jboolean {
    unowned
        .with_env(|env| -> Result<_, BridgeError> {
            let _vault = lock_vault()?;
            let public = required_bytes(env, &public, 1952)?;
            let message = required_bytes(env, &message, vault::MAX_MESSAGE)?;
            let context = required_bytes(env, &context, 255)?;
            let signature = required_bytes(env, &signature, 3309)?;
            Ok(Vault::verify(&public, &message, &context, &signature)?)
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeDerive<'a>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    algorithm: jint,
    handles: JLongArray<'a>,
    first: JByteArray<'a>,
    second: JByteArray<'a>,
    kind: jint,
) -> jlong {
    unowned
        .with_env(|env| -> Result<_, BridgeError> {
            let mut vault = lock_vault()?;
            if handles.as_raw().is_null() {
                return Err(BridgeError::Code("E_INVALID_ARGUMENT"));
            }
            let length = handles.len(env)?;
            if length == 0 || length > vault::MAX_KDF_INPUTS {
                return Err(BridgeError::Code("E_LIMIT"));
            }
            let mut ids = vec![0; length];
            handles.get_region(env, 0, &mut ids)?;
            let handles: Vec<Handle> = ids.into_iter().map(token).collect::<Result<_, _>>()?;
            let first = required_bytes(env, &first, vault::MAX_PUBLIC_INPUT)?;
            let second = required_bytes(env, &second, vault::MAX_PUBLIC_INPUT)?;
            let kind = usage(kind)?;
            id(match algorithm {
                1 => vault.hkdf_sha3_512(&handles, &first, &second, kind)?,
                2 => vault.kmac256(&handles, &first, &second, kind)?,
                3 if second.is_empty() => vault.blake3_derive_key(
                    &handles,
                    std::str::from_utf8(&first)
                        .map_err(|_| BridgeError::Code("E_INVALID_ARGUMENT"))?,
                    kind,
                )?,
                _ => return Err(BridgeError::Code("E_INVALID_ARGUMENT")),
            })
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeOpenXgen<
    'a,
>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    handle: jlong,
    salt: JByteArray<'a>,
    static_aad: JByteArray<'a>,
) -> jlong {
    unowned
        .with_env(|env| -> Result<_, BridgeError> {
            let vault = lock_vault()?;
            let salt = optional_bytes(env, &salt, GenCypher::SALT_MAX_LEN)?;
            let aad = aad_bytes(env, &static_aad)?;
            insert_session(vault.xgen(
                token(handle)?,
                SymmetricOptions {
                    salt: salt.as_deref().map(Vec::as_slice),
                    pepper: None,
                    aad_static: aad.as_deref().map(Vec::as_slice),
                },
            )?)
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeSeal<'a>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    handle: jlong,
    sealing: jlong,
    aad: JByteArray<'a>,
) -> JByteArray<'a> {
    unowned
        .with_env(|env| -> Result<_, BridgeError> {
            let vault = lock_vault()?;
            let aad = required_bytes(env, &aad, vault::MAX_PUBLIC_INPUT)?;
            Ok(env.byte_array_from_slice(&vault.seal(token(handle)?, token(sealing)?, &aad)?)?)
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeUnseal<'a>(
    mut unowned: EnvUnowned<'a>,
    _this: JObject<'a>,
    blob: JByteArray<'a>,
    sealing: jlong,
    aad: JByteArray<'a>,
    kind: jint,
) -> jlong {
    unowned
        .with_env(|env| -> Result<_, BridgeError> {
            let mut vault = lock_vault()?;
            let blob = required_bytes(env, &blob, vault::MAX_SEALED_BYTES)?;
            let aad = required_bytes(env, &aad, vault::MAX_PUBLIC_INPUT)?;
            id(vault.unseal(&blob, token(sealing)?, &aad, usage(kind)?)?)
        })
        .resolve::<SanitizedErrorPolicy>()
}
