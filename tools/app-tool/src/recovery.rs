//! Explicit user recovery companion. Only regular owned files are accepted;
//! no USB/partition/Device Lab transport or personal data enters diagnostics.
use gen_apps::ApplicationManager;
use gen_crypto::{RecoveryAccess, RecoveryKit, RecoverySecret};
use gen_host::FileDisk;
use gen_runtime::Runtime;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;
mod media;
mod online;
mod publishing;

pub fn handles(args: &[String]) -> bool {
    if publishing::handles(args) {
        return true;
    }
    if media::handles(args) {
        return true;
    }
    args.first().is_some_and(|a| {
        matches!(
            a.as_str(),
            "recovery-kit-create"
                | "recovery-kit-export"
                | "recovery-kit-verify"
                | "recovery-kit-import"
                | "recovery-kit-status"
                | "recovery-kit-abandon"
                | "cloud-sign-in"
                | "cloud-recover"
                | "cloud-enroll"
                | "cloud-enroll-resume"
                | "cloud-retry"
                | "cloud-key-create"
        )
    })
}
fn err<T: core::fmt::Debug>(e: T) -> String {
    format!("recovery_operation_failed:{e:?}")
}
fn anchor(text: &str) -> Result<[u8; 32], String> {
    if text.len() != 64
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("recovery_anchor_invalid".into());
    }
    let mut out = [0; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16)
            .map_err(|_| "recovery_anchor_invalid")?;
    }
    if out == [0; 32] {
        return Err("recovery_anchor_invalid".into());
    }
    Ok(out)
}
fn read(path: &str, limit: usize, private: bool) -> Result<Zeroizing<Vec<u8>>, String> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| "recovery_input_unavailable")?;
    let meta = file.metadata().map_err(|_| "recovery_input_metadata")?;
    if !meta.is_file()
        || meta.len() > limit as u64
        || private && meta.permissions().mode() & 0o077 != 0
    {
        return Err("recovery_input_not_private_regular_file".into());
    }
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "recovery_input_read")?;
    if bytes.len() > limit {
        return Err("recovery_input_capacity".into());
    }
    Ok(bytes)
}
fn write_new(path: &str, bytes: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| "recovery_output_exists_or_unavailable")?;
    file.write_all(bytes).map_err(|_| "recovery_output_write")?;
    file.sync_all().map_err(|_| "recovery_output_sync")?;
    drop(file);
    fs::File::open(
        Path::new(path)
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )
    .map_err(|_| "recovery_directory_open")?
    .sync_all()
    .map_err(|_| "recovery_directory_sync")?;
    Ok(())
}
fn unlock(path: &str, password: &mut [u8]) -> Result<Runtime<FileDisk>, String> {
    let disk = FileDisk::open(path).map_err(|_| "recovery_volume_unavailable_or_in_use")?;
    let mut runtime = Runtime::mount(disk).map_err(err)?;
    runtime
        .unlock(&mut ApplicationManager::new(), password, 0)
        .map_err(err)?;
    Ok(runtime)
}
struct Temporary(PathBuf);
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn fresh_password() -> Result<Zeroizing<Vec<u8>>, String> {
    let mut raw = Zeroizing::new([0; 32]);
    gen_crypto::random(raw.as_mut()).map_err(err)?;
    let mut text = Zeroizing::new(Vec::with_capacity(64));
    let chars = b"0123456789abcdef";
    for b in raw.iter() {
        text.push(chars[usize::from(b >> 4)]);
        text.push(chars[usize::from(b & 15)]);
    }
    Ok(text)
}
/// Real import, file close and remount; source keys/profile cannot decrypt the
/// destination. The temporary volume never becomes a Cloud-authenticated device.
fn independent_import(
    bytes: &[u8],
    secret: &RecoverySecret,
    anchor: [u8; 32],
    origin: &str,
    path: Option<&str>,
    password: Option<&[u8]>,
) -> Result<(), String> {
    let mut random = Zeroizing::new([0; 16]);
    gen_crypto::random(random.as_mut()).map_err(err)?;
    let temporary = Temporary(std::env::temp_dir().join(format!(
        "ogen-recovery-check-{}-{}",
        std::process::id(),
        super::hex(random.as_ref())
    )));
    let output = path
        .map(PathBuf::from)
        .unwrap_or_else(|| temporary.0.clone());
    let password = match password {
        Some(value) => Zeroizing::new(value.to_vec()),
        None => fresh_password()?,
    };
    let disk = FileDisk::create(&output, 8 * 1024 * 1024)
        .map_err(|_| "recovery_destination_exists_or_unavailable")?;
    let mut runtime = Runtime::format(disk).map_err(err)?;
    let mut provision_password = Zeroizing::new(password.to_vec());
    runtime
        .provision(&mut ApplicationManager::new(), &mut provision_password, 0)
        .map_err(err)?;
    let expected = runtime
        .import_recovery_canary(bytes, secret, anchor, origin)
        .map_err(err)?;
    drop(runtime.into_device());
    let mut reopen_password = Zeroizing::new(password.to_vec());
    let mut reopened = unlock(
        output.to_str().ok_or("recovery_destination_encoding")?,
        &mut reopen_password,
    )?;
    if reopened.verify_imported_recovery_canary().map_err(err)? != expected {
        return Err("recovery_independent_import_mismatch".into());
    }
    drop(reopened.into_device());
    Ok(())
}
fn verify(
    runtime: &mut Runtime<FileDisk>,
    kit_path: &str,
    secret_path: &str,
) -> Result<(), String> {
    let bytes = read(kit_path, gen_crypto::RECOVERY_KIT_LIMIT, false)?;
    let expected = runtime.export_cloud_recovery_kit().map_err(err)?;
    if gen_crypto::digest(&bytes) != gen_crypto::digest(&expected) {
        return Err("recovery_kit_does_not_match_profile".into());
    }
    let kit = RecoveryKit::decode(&bytes).map_err(err)?;
    let status = runtime
        .cloud_recovery_status()
        .map_err(err)?
        .ok_or("recovery_setup_missing")?;
    let mut code = read(secret_path, 72, true)?;
    let secret = RecoverySecret::parse(&mut code).map_err(err)?;
    independent_import(
        &bytes,
        &secret,
        status.owner_anchor,
        &kit.origin,
        None,
        None,
    )?;
    let access =
        RecoveryAccess::open(&kit, &secret, status.owner_anchor, &kit.origin).map_err(err)?;
    let signature = access
        .sign_challenge(&runtime.recovery_verification_challenge().map_err(err)?)
        .map_err(err)?;
    runtime
        .confirm_recovery_verification(status.kit_digest, &signature)
        .map_err(err)
}
pub fn run(args: &[String]) -> Result<(), String> {
    if publishing::handles(args) {
        return publishing::run(args);
    }
    if media::handles(args) {
        return media::run(args);
    }
    if args.first().is_some_and(|a| a.starts_with("cloud-")) {
        return online::run(args);
    }
    let mut password = super::password()?;
    match args.first().map(String::as_str) {
        Some("recovery-kit-status") if args.len()==2=>{
            let mut runtime=unlock(&args[1],&mut password)?;
            let value=match runtime.cloud_recovery_status().map_err(err)?{Some(status)=>serde_json::json!({"prepared":true,"verified":status.verified,"owner_anchor":super::hex(&status.owner_anchor),"kit_digest":super::hex(&status.kit_digest)}),None=>serde_json::json!({"prepared":false})};println!("{value}");Ok(())
        }
        Some("recovery-kit-abandon") if args.len()==3=>{
            let mut runtime=unlock(&args[1],&mut password)?;runtime.abandon_unverified_cloud_recovery(anchor(&args[2])?).map_err(err)?;
            println!("{}",serde_json::json!({"unverified_ceremony_abandoned":true,"wallet_keys_retained":true}));Ok(())
        }
        Some("recovery-kit-create") if args.len() == 5 => {
            if args[3] == args[4] || Path::new(&args[3]).exists() || Path::new(&args[4]).exists() {
                return Err("recovery_outputs_must_be_distinct_new_files".into());
            }
            let mut runtime = unlock(&args[1], &mut password)?;
            let secret = runtime.prepare_cloud_recovery(&args[2]).map_err(err)?;
            // Secret first: interruption never regenerates a different secret.
            write_new(&args[4], secret.display_code().as_ref())?;
            write_new(&args[3], &runtime.export_cloud_recovery_kit().map_err(err)?)?;
            verify(&mut runtime, &args[3], &args[4])?;
            let status = runtime.cloud_recovery_status().map_err(err)?.ok_or("recovery_setup_missing")?;
            println!("{}", serde_json::json!({
                "kit_exported": true, "file_reopened": true, "independent_import_verified": true,
                "cloud_admission_tested": false, "owner_anchor": super::hex(&status.owner_anchor),
                "kit_digest": super::hex(&status.kit_digest),
            }));
            Ok(())
        }
        Some("recovery-kit-export") if args.len() == 3 => {
            let mut runtime = unlock(&args[1], &mut password)?;
            write_new(&args[2], &runtime.export_cloud_recovery_kit().map_err(err)?)?;
            let status = runtime.cloud_recovery_status().map_err(err)?.ok_or("recovery_setup_missing")?;
            println!("{}", serde_json::json!({
                "kit_exported": true, "recovery_verified": status.verified,
                "owner_anchor": super::hex(&status.owner_anchor), "kit_digest": super::hex(&status.kit_digest),
            }));
            Ok(())
        }
        Some("recovery-kit-verify") if args.len() == 4 => {
            let mut runtime = unlock(&args[1], &mut password)?;
            verify(&mut runtime, &args[2], &args[3])?;
            let status = runtime.cloud_recovery_status().map_err(err)?.ok_or("recovery_setup_missing")?;
            println!("{}", serde_json::json!({
                "file_reopened": true, "independent_import_verified": true, "cloud_admission_tested": false,
                "owner_anchor": super::hex(&status.owner_anchor), "kit_digest": super::hex(&status.kit_digest),
            }));
            Ok(())
        }
        Some("recovery-kit-import") if args.len() == 6 => {
            let bytes = read(&args[2], gen_crypto::RECOVERY_KIT_LIMIT, false)?;
            let mut code = read(&args[3], 72, true)?;
            let secret = RecoverySecret::parse(&mut code).map_err(err)?;
            independent_import(&bytes, &secret, anchor(&args[5])?, &args[4], Some(&args[1]), Some(&password))?;
            println!("{}", serde_json::json!({"local_import_verified": true, "cloud_admission_required": true}));
            Ok(())
        }
        _ => Err(concat!(
            "usage: recovery-kit-create <closed-image> <https-origin> <new-kit-file> <separate-new-secret-file> | ",
            "recovery-kit-export <closed-image> <new-kit-file> | ",
            "recovery-kit-verify <closed-image> <kit-file> <secret-file> | ",
            "recovery-kit-import <new-image> <kit-file> <secret-file> <https-origin> <trusted-owner-anchor> ",
            "(profile password on stdin)",
        ).into()),
    }
}
