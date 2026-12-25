#[path = "../../../crates/package/tests/support/mod.rs"]
mod elf;
use gen_app_contract::*;
use gen_apps::ApplicationManager;
use gen_crypto::{Usage, Vault};
use gen_host::FileDisk;
use gen_runtime::{ExecutionTarget, Publisher, Runtime};
use gen_system::account::{AccountId, VerifiedAccount};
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
#[test]
fn a_closed_pc_profile_with_installed_x86_package_is_recoverable_without_executing_foreign_code() {
    let mut nonce = [0; 16];
    gen_crypto::random(&mut nonce).unwrap();
    let folder = Folder(std::env::temp_dir().join(format!(
        "ogen-pc-recovery-{}-{:02x?}",
        std::process::id(),
        nonce
    )));
    fs::create_dir(&folder.0).unwrap();
    let image = folder.0.join("pc.img");
    let kit = folder.0.join("kit");
    let secret = folder.0.join("separate-secret");
    let target = ExecutionTarget {
        architecture: ExecutableArchitecture::X86_64,
        surface: SURFACE_WINDOWED,
        width: 1280,
        height: 800,
        inputs: INPUT_POINTER | INPUT_KEYBOARD,
    };
    let mut runtime =
        Runtime::format_for(FileDisk::create(&image, 8 * 1024 * 1024).unwrap(), target).unwrap();
    let mut manager = ApplicationManager::new();
    let password = b"closed pc data recovery fixture";
    runtime
        .provision(&mut manager, &mut password.to_vec(), 0)
        .unwrap();
    runtime.cloud_identity().unwrap();
    runtime
        .bind_account(
            &mut manager,
            VerifiedAccount {
                id: AccountId([9; 32]),
            },
            0,
        )
        .unwrap();
    let envelope = gen_crypto::PortableEnvelope::decode(
        &runtime
            .create_portable_portfolio_key([4; 32], 1, key_portfolio::Algorithm::MlDsa65)
            .unwrap(),
    )
    .unwrap();
    let expected = envelope.descriptor.fingerprint;
    let public = runtime.cloud_identity().unwrap().public_key;
    runtime
        .import_portable_portfolio_key(&envelope, &public)
        .unwrap();
    let manifest = AppManifest {
        target: Some(ExecutableTarget {
            architecture: ExecutableArchitecture::X86_64,
            surfaces: SURFACE_WINDOWED,
            viewport: ViewportConstraints {
                min_width: 480,
                min_height: 320,
                max_width: 1600,
                max_height: 1200,
            },
            required_inputs: INPUT_KEYBOARD,
        }),
        bundle: Text::literal("org.ogen.pc-recovery-fixture"),
        name: Text::literal("PC fixture"),
        description: Text::EMPTY,
        version: 1,
        abi: 5,
        permissions: Permissions::NONE,
        data_schema: 1,
        icon_color: 0x85cbb5,
        fields: [None; FIELD_CAPACITY],
        integration: None,
    };
    let mut executable = elf::valid();
    executable[18..20].copy_from_slice(&(ExecutableArchitecture::X86_64 as u16).to_le_bytes());
    let mut signer = Vault::default();
    let key = signer.generate(Usage::MlDsa65Private).unwrap();
    let package =
        gen_package::sign_with_resources(&manifest, &executable, &[], &signer, key).unwrap();
    let review = runtime.review(&manager, &package).unwrap();
    runtime
        .approve_publisher(
            &manager,
            Publisher {
                fingerprint: review.publisher,
                label: Text::literal("Fixture"),
            },
        )
        .unwrap();
    let review = runtime.review(&manager, &package).unwrap();
    let app = runtime.install(&mut manager, &package, &review, 0).unwrap();
    drop(runtime.into_device());
    let mut child = Command::new(env!("CARGO_BIN_EXE_gen-app-tool"))
        .args([
            "recovery-kit-create",
            image.to_str().unwrap(),
            "https://cloud.ogen.test",
            kit.to_str().unwrap(),
            secret.to_str().unwrap(),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(password).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["independent_import_verified"], true);
    let mut reopened = Runtime::mount(FileDisk::open(&image).unwrap()).unwrap();
    let mut manager = ApplicationManager::new();
    reopened
        .unlock(&mut manager, &mut password.to_vec(), 0)
        .unwrap();
    assert_eq!(
        reopened
            .verify_portable_portfolio_key([4; 32], 1, key_portfolio::Algorithm::MlDsa65)
            .unwrap(),
        expected
    );
    let instance = manager.launch(app, 0).unwrap();
    let before = fs::read(&image).unwrap();
    assert_eq!(
        reopened.load_for_execution(&manager, instance),
        Err(AppError::Unsupported)
    );
    assert_eq!(
        fs::read(&image).unwrap(),
        before,
        "ISA denial never rewrites the user's installed image"
    );
    assert!(reopened.unlocked());
    let code = fs::read(&secret).unwrap();
    assert!(!output.stdout.windows(code.len()).any(|bytes| bytes == code));
    assert!(!output.stderr.windows(code.len()).any(|bytes| bytes == code));
}
