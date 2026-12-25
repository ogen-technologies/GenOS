#[path = "../../../crates/package/tests/support/mod.rs"]
mod elf;
use gen_app_contract::*;
use gen_crypto::{Usage, Vault};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};
struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn folder() -> Folder {
    use std::os::unix::fs::DirBuilderExt;
    let mut bytes = [0; 16];
    gen_crypto::random(&mut bytes).unwrap();
    let path = std::env::temp_dir().join(format!(
        "ogen-store-cli-{}-{:x?}",
        std::process::id(),
        bytes
    ));
    fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
    Folder(path)
}
fn cli(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_gen-app-tool"))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}
#[test]
fn offline_review_and_bad_confirmation_do_not_send_requests_or_expose_grants() {
    use std::os::unix::fs::{OpenOptionsExt, symlink};
    let f = folder();
    let mut vault = Vault::default();
    let key = vault.generate(Usage::MlDsa65Private).unwrap();
    let manifest = AppManifest {
        target: None,
        bundle: Text::literal("org.test.cli"),
        name: Text::literal("CLI"),
        description: Text::EMPTY,
        version: 1,
        abi: 4,
        permissions: Permissions::NONE,
        data_schema: 1,
        icon_color: 0,
        fields: [None; FIELD_CAPACITY],
        integration: None,
    };
    let package = gen_package::sign(&manifest, &elf::valid(), &vault, key).unwrap();
    let file = f.0.join("app.ogenapp");
    fs::write(&file, &package).unwrap();
    let result = cli(&["store-review", file.to_str().unwrap()]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["build_provided"], false);
    assert_eq!(report["artifacts"].as_array().unwrap().len(), 1);
    let token = "87".repeat(32);
    let grant = f.0.join("grant.json");
    let metadata = serde_json::json!({"schema":"ogen.store.private-grant.v1","token":token,"grantId":gen_cloud::hex(&gen_crypto::digest(&[0x87;32])),"epoch":1,"publisher":report["publisher"],"audience":"https://store.ogen.test","expiresAt":9999999999u64});
    let mut handle = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&grant)
        .unwrap();
    handle
        .write_all(&serde_json::to_vec(&metadata).unwrap())
        .unwrap();
    drop(handle);
    let ca = f.0.join("CA.pem");
    fs::write(
        &ca,
        b"test CA is never used because confirmation fails first",
    )
    .unwrap();
    let journal = f.0.join("request.json");
    let denied = cli(&[
        "store-publish",
        "https://store.ogen.test",
        ca.to_str().unwrap(),
        grant.to_str().unwrap(),
        journal.to_str().unwrap(),
        &"01".repeat(32),
        file.to_str().unwrap(),
    ]);
    assert!(!denied.status.success());
    assert!(!journal.exists());
    let alias = f.0.join("grant-link");
    symlink(&grant, &alias).unwrap();
    let blocked = cli(&[
        "store-enroll",
        "https://store.ogen.test",
        ca.to_str().unwrap(),
        alias.to_str().unwrap(),
    ]);
    assert!(!blocked.status.success());
    for output in [&result, &denied, &blocked] {
        assert!(!String::from_utf8_lossy(&output.stdout).contains(&token));
        assert!(!String::from_utf8_lossy(&output.stderr).contains(&token));
    }
    let mut corrupted = package;
    let last = corrupted.len() - 1;
    corrupted[last] ^= 1;
    fs::write(&file, corrupted).unwrap();
    assert!(
        !cli(&["store-review", file.to_str().unwrap()])
            .status
            .success()
    );
}

#[test]
fn studio_package_review_reports_the_signed_canonical_project_not_a_synthetic_source() {
    use gen_studio::{Project, codec, compile::Program};
    let f = folder();
    let mut document = Project::new([3; 32], "org.test.studio-review", "Studio review").unwrap();
    document.revision = 8;
    let source = gen_crypto::digest(&codec::encode(&document).unwrap());
    let program = Program::compile(document.clone())
        .unwrap()
        .encode()
        .unwrap();
    let mut vault = Vault::default();
    let key = vault.generate(Usage::MlDsa65Private).unwrap();
    let manifest = AppManifest {
        bundle: document.bundle,
        name: document.name,
        version: document.version,
        description: Text::EMPTY,
        abi: PROJECT_ABI_VERSION,
        permissions: Permissions::NONE,
        data_schema: 1,
        icon_color: 0,
        fields: [None; FIELD_CAPACITY],
        integration: None,
        target: Some(ExecutableTarget {
            architecture: ExecutableArchitecture::Aarch64,
            surfaces: SURFACE_COMPACT | SURFACE_WINDOWED,
            viewport: ViewportConstraints {
                min_width: 240,
                min_height: 220,
                max_width: 1600,
                max_height: 1200,
            },
            required_inputs: 0,
        }),
    };
    let bytes =
        gen_package::sign_with_program(&manifest, &elf::valid(), &program, &vault, key).unwrap();
    let file = f.0.join("project.ogenapp");
    fs::write(&file, bytes).unwrap();
    let result = cli(&["store-review", file.to_str().unwrap()]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["project"], gen_cloud::hex(&document.id));
    assert_eq!(report["projectRevision"], document.revision);
    assert_eq!(report["sourceDigest"], gen_cloud::hex(&source));
    assert_eq!(report["build_provided"], false);
}
