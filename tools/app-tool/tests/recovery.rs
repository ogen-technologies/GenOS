use gen_apps::ApplicationManager;
use gen_host::FileDisk;
use gen_runtime::Runtime;
use gen_system::account::{AccountId, Session, VerifiedAccount};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn folder() -> Folder {
    let mut nonce = [0; 16];
    gen_crypto::random(&mut nonce).unwrap();
    let p = std::env::temp_dir().join(format!(
        "ogen-kit-cli-{}-{:02x?}",
        std::process::id(),
        nonce
    ));
    fs::create_dir(&p).unwrap();
    Folder(p)
}
fn cli(args: &[&str], password: &[u8]) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_gen-app-tool"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(password).unwrap();
    child.wait_with_output().unwrap()
}
fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}
#[test]
fn exchange_media_is_durable_reopened_and_verified_without_secret_output() {
    use std::os::unix::{fs::OpenOptionsExt, fs::symlink};
    let f = folder();
    let source_path = f.0.join("media-source.img");
    let medium_path = f.0.join("recovery-medium.img");
    let secret_path = f.0.join("separate.secret");
    let password = b"media source fixture password";
    let mut apps = ApplicationManager::new();
    let mut source =
        Runtime::format(FileDisk::create(&source_path, 8 * 1024 * 1024).unwrap()).unwrap();
    source
        .provision(&mut apps, &mut password.to_vec(), 0)
        .unwrap();
    source.cloud_identity().unwrap();
    source
        .bind_account(
            &mut apps,
            VerifiedAccount {
                id: AccountId([7; 32]),
            },
            0,
        )
        .unwrap();
    let secret = source
        .prepare_cloud_recovery("https://cloud.ogen.test")
        .unwrap();
    let code = secret.display_code();
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&secret_path)
        .unwrap();
    file.write_all(code.as_ref()).unwrap();
    file.sync_all().unwrap();
    drop(file);
    drop(source.into_device());
    let created = cli(&["recovery-media-create", text(&medium_path)], b"");
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&created.stdout).unwrap();
    let id = report["medium"].as_str().unwrap();
    assert_eq!(report["contains_recovery_secret"], false);
    let locked = FileDisk::open(&source_path).unwrap();
    let before = fs::read(&medium_path).unwrap();
    let denied = cli(
        &[
            "recovery-media-export",
            text(&source_path),
            text(&medium_path),
            id,
        ],
        password,
    );
    assert!(!denied.status.success());
    assert_eq!(fs::read(&medium_path).unwrap(), before);
    drop(locked);
    let exported = cli(
        &[
            "recovery-media-export",
            text(&source_path),
            text(&medium_path),
            id,
        ],
        password,
    );
    assert!(
        exported.status.success(),
        "{}",
        String::from_utf8_lossy(&exported.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&exported.stdout).unwrap();
    assert_eq!(
        report["verified"], false,
        "export is not an independent import proof"
    );
    let verified = cli(
        &[
            "recovery-media-verify",
            text(&source_path),
            text(&medium_path),
            id,
            text(&secret_path),
        ],
        password,
    );
    assert!(
        verified.status.success(),
        "{}",
        String::from_utf8_lossy(&verified.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&verified.stdout).unwrap();
    assert_eq!(report["independent_profile_remounted"], true);
    let alias = f.0.join("medium-link");
    symlink(&medium_path, &alias).unwrap();
    let rejected = cli(
        &[
            "recovery-media-export",
            text(&source_path),
            text(&alias),
            id,
        ],
        password,
    );
    assert!(!rejected.status.success());
    for output in [&created, &denied, &exported, &verified, &rejected] {
        assert!(
            !output
                .stdout
                .windows(code.len())
                .any(|bytes| bytes == code.as_ref())
        );
        assert!(
            !output
                .stderr
                .windows(code.len())
                .any(|bytes| bytes == code.as_ref())
        );
    }
}
#[test]
fn kit_files_are_reopened_imported_into_a_new_profile_and_live_image_is_refused() {
    let f = folder();
    let disk = f.0.join("source.img");
    let kit = f.0.join("personal.ogenkit");
    let secret = f.0.join("personal.secret");
    let destination = f.0.join("restored.img");
    let password = b"source fixture password";
    let mut manager = ApplicationManager::new();
    let mut source = Runtime::format(FileDisk::create(&disk, 8 * 1024 * 1024).unwrap()).unwrap();
    source
        .provision(&mut manager, &mut password.to_vec(), 0)
        .unwrap();
    source.cloud_identity().unwrap();
    source
        .bind_account(
            &mut manager,
            VerifiedAccount {
                id: AccountId([7; 32]),
            },
            0,
        )
        .unwrap();
    drop(source.into_device());
    let output = cli(
        &[
            "recovery-kit-create",
            text(&disk),
            "https://cloud.ogen.test",
            text(&kit),
            text(&secret),
        ],
        password,
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["independent_import_verified"], true);
    let code = fs::read(&secret).unwrap();
    assert!(!output.stdout.windows(code.len()).any(|b| b == code));
    assert!(!output.stderr.windows(code.len()).any(|b| b == code));
    let mut source = Runtime::mount(FileDisk::open(&disk).unwrap()).unwrap();
    source
        .unlock(&mut ApplicationManager::new(), &mut password.to_vec(), 0)
        .unwrap();
    let status = source.cloud_recovery_status().unwrap().unwrap();
    assert!(status.verified);
    let blocked = f.0.join("blocked.ogenkit");
    let rejected = cli(
        &["recovery-kit-export", text(&disk), text(&blocked)],
        password,
    );
    assert!(!rejected.status.success());
    assert!(!blocked.exists());
    drop(source.into_device());
    let anchor = status
        .owner_anchor
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let out = cli(
        &[
            "recovery-kit-import",
            text(&destination),
            text(&kit),
            text(&secret),
            "https://cloud.ogen.test",
            &anchor,
        ],
        b"destination fixture password",
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut restored = Runtime::mount(FileDisk::open(&destination).unwrap()).unwrap();
    restored
        .unlock(
            &mut ApplicationManager::new(),
            &mut b"destination fixture password".to_vec(),
            0,
        )
        .unwrap();
    restored.verify_imported_recovery_canary().unwrap();
    assert_eq!(restored.session(), Session::Guest);
    drop(restored.into_device());
    let mut broken = fs::read(&kit).unwrap();
    let last = broken.len() - 1;
    broken[last] ^= 1;
    fs::write(&kit, broken).unwrap();
    let out = cli(
        &[
            "recovery-kit-verify",
            text(&disk),
            text(&kit),
            text(&secret),
        ],
        password,
    );
    assert!(!out.status.success());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&secret).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn failed_secret_export_has_an_explicit_cas_recovery_path_without_losing_profile_keys() {
    let f = folder();
    let disk = f.0.join("source.img");
    let password = b"abandon CLI fixture password";
    let mut manager = ApplicationManager::new();
    let mut runtime = Runtime::format(FileDisk::create(&disk, 8 * 1024 * 1024).unwrap()).unwrap();
    runtime
        .provision(&mut manager, &mut password.to_vec(), 0)
        .unwrap();
    runtime.cloud_identity().unwrap();
    runtime
        .bind_account(
            &mut manager,
            VerifiedAccount {
                id: AccountId([7; 32]),
            },
            0,
        )
        .unwrap();
    drop(runtime.into_device());
    let kit = f.0.join("kit");
    let unwritable = f.0.join("missing/secret");
    let failed = cli(
        &[
            "recovery-kit-create",
            text(&disk),
            "https://cloud.ogen.test",
            text(&kit),
            text(&unwritable),
        ],
        password,
    );
    assert!(!failed.status.success());
    assert!(!kit.exists());
    let status = cli(&["recovery-kit-status", text(&disk)], password);
    assert!(status.status.success());
    let status: serde_json::Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["verified"], false);
    let digest = status["kit_digest"].as_str().unwrap();
    assert!(
        !cli(
            &["recovery-kit-abandon", text(&disk), &"05".repeat(32)],
            password
        )
        .status
        .success()
    );
    assert!(
        cli(&["recovery-kit-abandon", text(&disk), digest], password)
            .status
            .success()
    );
    let secret = f.0.join("rescued.secret");
    assert!(
        cli(
            &[
                "recovery-kit-create",
                text(&disk),
                "https://cloud.ogen.test",
                text(&kit),
                text(&secret)
            ],
            password
        )
        .status
        .success()
    );
    let next = cli(&["recovery-kit-status", text(&disk)], password);
    let status: serde_json::Value = serde_json::from_slice(&next.stdout).unwrap();
    assert_eq!(status["verified"], true);
    assert!(
        !cli(
            &[
                "recovery-kit-abandon",
                text(&disk),
                status["kit_digest"].as_str().unwrap()
            ],
            password
        )
        .status
        .success()
    );
}
