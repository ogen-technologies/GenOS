//! Small, defensive JNI boundary for the Android Gen Cypher 2.0 AAR.
//!
//! Java/Kotlin never receives a Rust pointer. A random opaque handle indexes an
//! `Arc<GenCypher>` so `close()` can safely race with an in-flight operation.

mod pq;

use std::{
    collections::HashMap,
    error::Error as StdError,
    fmt,
    fs::{self, File, OpenOptions},
    io::{BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};

use gen_cypher::{
    DecodeFormat, Error as CoreError, FileCipher, FileOptions, FileStats, GenCypher,
    SymmetricOptions,
};
use jni::{
    Env, EnvUnowned,
    errors::{Error as JniError, ErrorPolicy, Result as JniResult},
    objects::{JByteArray, JLongArray, JObject, JObjectArray, JString},
    sys::{jint, jlong},
};
use zeroize::{Zeroize, Zeroizing};

const API_VERSION: jint = 3;
const ERROR_PREFIX: &str = "GEN_CYPHER_V3:";
const MAX_SESSIONS: usize = 128;
const FILE_STATS_FIELDS: usize = 5;
const TEMP_ATTEMPTS: usize = 16;

type Session = Arc<GenCypher>;
type Sessions = HashMap<u64, Session>;

static SESSIONS: OnceLock<Mutex<Sessions>> = OnceLock::new();

#[derive(Debug)]
enum BridgeError {
    Core(CoreError),
    Jni,
    Code(&'static str),
}

impl BridgeError {
    const fn code(&self) -> &'static str {
        match self {
            Self::Core(CoreError::Authentication | CoreError::InvalidFormat(_)) => {
                "E_AUTHENTICATION"
            }
            Self::Core(CoreError::InvalidArgument(_)) => "E_INVALID_ARGUMENT",
            Self::Core(CoreError::Limit(_)) => "E_LIMIT",
            Self::Core(CoreError::Io(_)) => "E_IO",
            Self::Core(CoreError::Crypto(_)) => "E_CRYPTO",
            Self::Jni => "E_JNI",
            Self::Code(code) => code,
        }
    }
}

impl fmt::Display for BridgeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.code())
    }
}

impl StdError for BridgeError {}

impl From<CoreError> for BridgeError {
    fn from(error: CoreError) -> Self {
        Self::Core(error)
    }
}

impl From<JniError> for BridgeError {
    fn from(_error: JniError) -> Self {
        Self::Jni
    }
}

/// Never return native details, key material, file paths, or panic payloads to Java.
struct SanitizedErrorPolicy;

impl<T: Default> ErrorPolicy<T, BridgeError> for SanitizedErrorPolicy {
    type Captures<'local: 'method, 'method> = ();

    fn on_error<'local: 'method, 'method>(
        env: &mut Env<'local>,
        _captures: &mut Self::Captures<'local, 'method>,
        error: BridgeError,
    ) -> JniResult<T> {
        if !env.exception_check() {
            let _ = env.throw(format!("{ERROR_PREFIX}{}", error.code()));
        }
        Ok(T::default())
    }

    fn on_panic<'local: 'method, 'method>(
        env: &mut Env<'local>,
        _captures: &mut Self::Captures<'local, 'method>,
        _payload: Box<dyn std::any::Any + Send + 'static>,
    ) -> JniResult<T> {
        if !env.exception_check() {
            let _ = env.throw(format!("{ERROR_PREFIX}E_INTERNAL"));
        }
        Ok(T::default())
    }

    fn on_internal_jni_error<'local: 'method, 'method>(
        _captures: &mut Self::Captures<'local, 'method>,
        _error: JniError,
    ) -> T {
        T::default()
    }

    fn on_internal_panic<'local: 'method, 'method>(
        _captures: &mut Self::Captures<'local, 'method>,
        _payload: Box<dyn std::any::Any + Send + 'static>,
    ) -> T {
        T::default()
    }
}

fn sessions() -> &'static Mutex<Sessions> {
    SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock_sessions() -> Result<MutexGuard<'static, Sessions>, BridgeError> {
    sessions()
        .lock()
        .map_err(|_| BridgeError::Code("E_INTERNAL"))
}

fn random_handle() -> Result<u64, BridgeError> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(|_| BridgeError::Code("E_RANDOM"))?;
    // Material handles reserve bit 62; these namespaces cannot alias.
    let handle = u64::from_le_bytes(bytes) & 0x3fff_ffff_ffff_ffff;
    bytes.zeroize();
    Ok(handle)
}

fn insert_session(cipher: GenCypher) -> Result<jlong, BridgeError> {
    let mut guard = lock_sessions()?;
    if guard.len() >= MAX_SESSIONS {
        return Err(BridgeError::Code("E_SESSION_LIMIT"));
    }
    for _ in 0..TEMP_ATTEMPTS {
        let handle = random_handle()?;
        if handle != 0 && !guard.contains_key(&handle) {
            guard.insert(handle, Arc::new(cipher));
            return i64::try_from(handle).map_err(|_| BridgeError::Code("E_INTERNAL"));
        }
    }
    Err(BridgeError::Code("E_RANDOM"))
}

fn session(handle: jlong) -> Result<Session, BridgeError> {
    let handle = u64::try_from(handle).map_err(|_| BridgeError::Code("E_SESSION_CLOSED"))?;
    if handle == 0 {
        return Err(BridgeError::Code("E_SESSION_CLOSED"));
    }
    lock_sessions()?
        .get(&handle)
        .cloned()
        .ok_or(BridgeError::Code("E_SESSION_CLOSED"))
}

fn remove_session(handle: jlong) -> Result<(), BridgeError> {
    if let Ok(handle) = u64::try_from(handle)
        && handle != 0
    {
        lock_sessions()?.remove(&handle);
    }
    Ok(())
}

fn required_bytes(
    env: &Env<'_>,
    value: &JByteArray<'_>,
    maximum: usize,
) -> Result<Zeroizing<Vec<u8>>, BridgeError> {
    if value.as_raw().is_null() {
        return Err(BridgeError::Code("E_INVALID_ARGUMENT"));
    }
    if value.len(env)? > maximum {
        return Err(BridgeError::Code("E_LIMIT"));
    }
    Ok(Zeroizing::new(env.convert_byte_array(value)?))
}

fn optional_bytes(
    env: &Env<'_>,
    value: &JByteArray<'_>,
    maximum: usize,
) -> Result<Option<Zeroizing<Vec<u8>>>, BridgeError> {
    if value.as_raw().is_null() {
        return Ok(None);
    }
    required_bytes(env, value, maximum).map(Some)
}

fn read_subkeys(
    env: &mut Env<'_>,
    values: &JObjectArray<'_, JByteArray<'_>>,
) -> Result<Vec<Zeroizing<Vec<u8>>>, BridgeError> {
    if values.as_raw().is_null() {
        return Err(BridgeError::Code("E_INVALID_ARGUMENT"));
    }
    let length = values.len(env)?;
    if length > GenCypher::SUBKEYS_MAX {
        return Err(BridgeError::Code("E_LIMIT"));
    }
    let mut output = Vec::with_capacity(length);
    for index in 0..length {
        let key = values.get_element(env, index)?;
        output.push(required_bytes(env, &key, GenCypher::KEY_MAX_LEN)?);
    }
    Ok(output)
}

fn java_string(env: &Env<'_>, value: &JString<'_>) -> Result<String, BridgeError> {
    if value.is_null() {
        return Err(BridgeError::Code("E_INVALID_ARGUMENT"));
    }
    let result = value.try_to_string(env)?;
    if result.is_empty() || result.as_bytes().contains(&0) {
        return Err(BridgeError::Code("E_INVALID_ARGUMENT"));
    }
    Ok(result)
}

fn aad_bytes(
    env: &Env<'_>,
    value: &JByteArray<'_>,
) -> Result<Option<Zeroizing<Vec<u8>>>, BridgeError> {
    optional_bytes(env, value, GenCypher::MAX_AAD_LEN)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeApiVersion(
    _env: EnvUnowned<'_>,
    _this: JObject<'_>,
) -> jint {
    API_VERSION
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeCreate<
    'caller,
>(
    mut unowned_env: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    master_key: JByteArray<'caller>,
    subkeys: JObjectArray<'caller, JByteArray<'caller>>,
    salt: JByteArray<'caller>,
    pepper: JByteArray<'caller>,
    static_aad: JByteArray<'caller>,
) -> jlong {
    unowned_env
        .with_env(|env| -> Result<jlong, BridgeError> {
            let master_key = required_bytes(env, &master_key, GenCypher::KEY_MAX_LEN)?;
            let subkeys = read_subkeys(env, &subkeys)?;
            let salt = optional_bytes(env, &salt, GenCypher::SALT_MAX_LEN)?;
            let pepper = optional_bytes(env, &pepper, GenCypher::MAX_PEPPER_LEN)?;
            let static_aad = aad_bytes(env, &static_aad)?;
            let subkey_refs: Vec<&[u8]> = subkeys.iter().map(|key| key.as_slice()).collect();
            let cipher = GenCypher::new(
                master_key.as_slice(),
                &subkey_refs,
                SymmetricOptions {
                    salt: salt.as_deref().map(Vec::as_slice),
                    pepper: pepper.as_deref().map(Vec::as_slice),
                    aad_static: static_aad.as_deref().map(Vec::as_slice),
                },
            )?;
            insert_session(cipher)
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeDestroy<
    'caller,
>(
    mut unowned_env: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    handle: jlong,
) {
    unowned_env
        .with_env(|_env| remove_session(handle))
        .resolve::<SanitizedErrorPolicy>();
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeCipherWidth<
    'caller,
>(
    mut unowned_env: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    handle: jlong,
) -> jint {
    unowned_env
        .with_env(|_env| {
            jint::try_from(session(handle)?.cipher_width())
                .map_err(|_| BridgeError::Code("E_INTERNAL"))
        })
        .resolve::<SanitizedErrorPolicy>()
}

fn transform_bytes<'local>(
    env: &mut Env<'local>,
    handle: jlong,
    input: &JByteArray<'_>,
    aad: &JByteArray<'_>,
    encrypt: bool,
) -> Result<JByteArray<'local>, BridgeError> {
    let cipher = session(handle)?;
    let input_limit = if encrypt {
        GenCypher::MAX_PLAINTEXT_LEN
    } else {
        GenCypher::MAX_INPUT_LEN
    };
    let input = required_bytes(env, input, input_limit)?;
    let aad = aad_bytes(env, aad)?;
    let mut output = if encrypt {
        cipher.encode(input.as_slice(), aad.as_deref().map(Vec::as_slice))?
    } else {
        cipher.decode(input.as_slice(), aad.as_deref().map(Vec::as_slice))?
    };
    let java_output = env.byte_array_from_slice(&output)?;
    output.zeroize();
    Ok(java_output)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeEncode<
    'caller,
>(
    mut unowned_env: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    handle: jlong,
    plaintext: JByteArray<'caller>,
    aad: JByteArray<'caller>,
) -> JByteArray<'caller> {
    unowned_env
        .with_env(|env| transform_bytes(env, handle, &plaintext, &aad, true))
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeDecode<
    'caller,
>(
    mut unowned_env: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    handle: jlong,
    envelope: JByteArray<'caller>,
    aad: JByteArray<'caller>,
) -> JByteArray<'caller> {
    unowned_env
        .with_env(|env| transform_bytes(env, handle, &envelope, &aad, false))
        .resolve::<SanitizedErrorPolicy>()
}

struct PendingOutput {
    path: PathBuf,
    file: Option<File>,
    committed: bool,
}

impl PendingOutput {
    fn create(destination: &Path) -> Result<Self, BridgeError> {
        if destination.exists() {
            return Err(BridgeError::Code("E_OUTPUT_EXISTS"));
        }
        let parent = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let file_name = destination
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(BridgeError::Code("E_INVALID_ARGUMENT"))?;

        for _ in 0..TEMP_ATTEMPTS {
            let suffix = random_handle()?;
            let path = parent.join(format!(".{file_name}.gen-cypher-v3-{suffix:016x}.tmp"));
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt as _;
                options.mode(0o600);
            }
            match options.open(&path) {
                Ok(file) => {
                    return Ok(Self {
                        path,
                        file: Some(file),
                        committed: false,
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(BridgeError::Core(CoreError::Io(error))),
            }
        }
        Err(BridgeError::Code("E_RANDOM"))
    }

    fn take_file(&mut self) -> Result<File, BridgeError> {
        self.file.take().ok_or(BridgeError::Code("E_INTERNAL"))
    }

    fn commit(mut self, destination: &Path) -> Result<(), BridgeError> {
        publish_noreplace(&self.path, destination).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                BridgeError::Code("E_OUTPUT_EXISTS")
            } else {
                BridgeError::Core(CoreError::Io(error))
            }
        })?;
        self.committed = true;
        Ok(())
    }
}

/// Atomically moves `source` to an absent `destination` without exposing partial plaintext.
/// Android `SELinux` denies hard links to app-data files, so use the kernel's no-replace rename.
#[cfg(any(target_os = "android", target_os = "linux"))]
fn publish_noreplace(source: &Path, destination: &Path) -> std::io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt as _};

    let source = CString::new(source.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let destination = CString::new(destination.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;

    // SAFETY: both path pointers are valid NUL-terminated byte strings for the duration of the
    // syscall. AT_FDCWD makes them relative to the process cwd when they are not absolute.
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            destination.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Non-Linux development hosts retain the same no-replace semantics where hard links exist.
#[cfg(not(any(target_os = "android", target_os = "linux")))]
fn publish_noreplace(source: &Path, destination: &Path) -> std::io::Result<()> {
    fs::hard_link(source, destination)?;
    fs::remove_file(source)
}

impl Drop for PendingOutput {
    fn drop(&mut self) {
        if !self.committed {
            self.file.take();
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn checked_file_options(
    chunk_size: jint,
    aad: Option<&[u8]>,
    max_output_bytes: jlong,
    decode_format: jint,
) -> Result<FileOptions<'_>, BridgeError> {
    let chunk_size =
        usize::try_from(chunk_size).map_err(|_| BridgeError::Code("E_INVALID_ARGUMENT"))?;
    let max_output_bytes =
        u64::try_from(max_output_bytes).map_err(|_| BridgeError::Code("E_INVALID_ARGUMENT"))?;
    let decode_format = match decode_format {
        3 => DecodeFormat::V3,
        1 => DecodeFormat::LegacyV1,
        0 => DecodeFormat::Auto,
        _ => return Err(BridgeError::Code("E_INVALID_ARGUMENT")),
    };
    Ok(FileOptions {
        chunk_size,
        aad,
        max_output_bytes,
        decode_format,
    })
}

fn transform_file(
    cipher: &GenCypher,
    input: &Path,
    output: &Path,
    options: FileOptions<'_>,
    encrypt: bool,
) -> Result<FileStats, BridgeError> {
    if input == output {
        return Err(BridgeError::Code("E_INVALID_ARGUMENT"));
    }
    let input_file = File::open(input).map_err(CoreError::Io)?;
    let input_length = input_file.metadata().map_err(CoreError::Io)?.len();
    let mut reader = BufReader::new(input_file);
    let mut pending = PendingOutput::create(output)?;
    let output_file = pending.take_file()?;
    let mut writer = BufWriter::new(output_file);
    let files = FileCipher::new(cipher);
    let stats = if encrypt {
        files.encode_v3(&mut reader, &mut writer, input_length, options)?
    } else {
        files.decode(&mut reader, &mut writer, options)?
    };
    writer.flush().map_err(CoreError::Io)?;
    writer.get_ref().sync_all().map_err(CoreError::Io)?;
    drop(writer);
    pending.commit(output)?;
    Ok(stats)
}

fn stats_array<'local>(
    env: &mut Env<'local>,
    stats: FileStats,
) -> Result<JLongArray<'local>, BridgeError> {
    let values = [
        i64::try_from(stats.input_bytes).map_err(|_| BridgeError::Code("E_LIMIT"))?,
        i64::try_from(stats.output_bytes).map_err(|_| BridgeError::Code("E_LIMIT"))?,
        i64::try_from(stats.records).map_err(|_| BridgeError::Code("E_LIMIT"))?,
        i64::from(stats.file_format_version),
        i64::try_from(stats.plaintext_chunk_size.unwrap_or_default())
            .map_err(|_| BridgeError::Code("E_LIMIT"))?,
    ];
    let output = JLongArray::new(env, FILE_STATS_FIELDS)?;
    output.set_region(env, 0, &values)?;
    Ok(output)
}

#[allow(clippy::too_many_arguments)]
fn transform_file_from_java<'local>(
    env: &mut Env<'local>,
    handle: jlong,
    input_path: &JString<'_>,
    output_path: &JString<'_>,
    chunk_size: jint,
    aad: &JByteArray<'_>,
    max_output_bytes: jlong,
    decode_format: jint,
    encrypt: bool,
) -> Result<JLongArray<'local>, BridgeError> {
    let cipher = session(handle)?;
    let input_path = java_string(env, input_path)?;
    let output_path = java_string(env, output_path)?;
    let aad = aad_bytes(env, aad)?;
    let options = checked_file_options(
        chunk_size,
        aad.as_deref().map(Vec::as_slice),
        max_output_bytes,
        decode_format,
    )?;
    let stats = transform_file(
        &cipher,
        Path::new(&input_path),
        Path::new(&output_path),
        options,
        encrypt,
    )?;
    stats_array(env, stats)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeEncodeFile<
    'caller,
>(
    mut unowned_env: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    handle: jlong,
    input_path: JString<'caller>,
    output_path: JString<'caller>,
    chunk_size: jint,
    aad: JByteArray<'caller>,
    max_output_bytes: jlong,
) -> JLongArray<'caller> {
    unowned_env
        .with_env(|env| {
            transform_file_from_java(
                env,
                handle,
                &input_path,
                &output_path,
                chunk_size,
                &aad,
                max_output_bytes,
                2,
                true,
            )
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_ogentechnologies_gencypher_v3_GenCypherV3Native_nativeDecodeFile<
    'caller,
>(
    mut unowned_env: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    handle: jlong,
    input_path: JString<'caller>,
    output_path: JString<'caller>,
    chunk_size: jint,
    aad: JByteArray<'caller>,
    max_output_bytes: jlong,
    decode_format: jint,
) -> JLongArray<'caller> {
    unowned_env
        .with_env(|env| {
            transform_file_from_java(
                env,
                handle,
                &input_path,
                &output_path,
                chunk_size,
                &aad,
                max_output_bytes,
                decode_format,
                false,
            )
        })
        .resolve::<SanitizedErrorPolicy>()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Vec<u8> {
        (1u8..=64).collect()
    }

    #[test]
    fn opaque_session_lifecycle_is_idempotent() {
        let key = key();
        let handle = insert_session(
            GenCypher::new(&key, &[], SymmetricOptions::default()).expect("valid test key"),
        )
        .expect("session insertion");
        assert!(session(handle).is_ok());
        remove_session(handle).expect("first close");
        remove_session(handle).expect("idempotent close");
        assert_eq!(
            session(handle).expect_err("closed handle must fail").code(),
            "E_SESSION_CLOSED"
        );
    }

    #[test]
    fn native_errors_have_only_stable_codes() {
        assert_eq!(
            BridgeError::Core(CoreError::Authentication).to_string(),
            "E_AUTHENTICATION"
        );
        assert_eq!(
            BridgeError::Core(CoreError::InvalidArgument("secret detail")).to_string(),
            "E_INVALID_ARGUMENT"
        );
    }

    #[test]
    fn pending_output_commit_is_atomic_and_never_replaces() {
        let directory = std::env::temp_dir().join(format!(
            "gen-cypher-v3-publish-{:016x}",
            random_handle().expect("random test directory")
        ));
        fs::create_dir(&directory).expect("create test directory");

        let destination = directory.join("published.bin");
        let mut pending = PendingOutput::create(&destination).expect("create pending output");
        let mut file = pending.take_file().expect("take pending file");
        file.write_all(b"authenticated")
            .expect("write pending file");
        file.sync_all().expect("sync pending file");
        drop(file);
        pending.commit(&destination).expect("commit output");
        assert_eq!(
            fs::read(&destination).expect("read output"),
            b"authenticated"
        );

        let mut collision = PendingOutput::create(&directory.join("unused.bin"))
            .expect("create collision candidate");
        let mut collision_file = collision.take_file().expect("take collision file");
        collision_file
            .write_all(b"new")
            .expect("write collision file");
        drop(collision_file);
        let error = collision
            .commit(&destination)
            .expect_err("an existing destination must never be replaced");
        assert_eq!(error.code(), "E_OUTPUT_EXISTS");
        assert_eq!(
            fs::read(&destination).expect("read original"),
            b"authenticated"
        );

        fs::remove_file(&destination).expect("remove test output");
        fs::remove_dir(&directory).expect("remove test directory");
    }
}
