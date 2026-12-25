//! Host-only cross-language fixture: real typed compilation/signature, synthetic
//! executable pages, ephemeral publisher. Outputs are never executed/installed.
#[path = "../tests/support/mod.rs"]
mod elf;
use gen_app_contract::*;
use gen_crypto::{Usage, Vault, digest};
use gen_studio::{Project, codec, compile::Program};
use std::{fs::OpenOptions, io::Write, path::Path};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn write(directory: &Path, name: &str, bytes: &[u8]) {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(directory.join(name))
        .unwrap();
    file.write_all(bytes).unwrap();
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    assert!(
        matches!(args.len(), 2 | 4),
        "fixture directory and optional ARM/x86 runner paths required"
    );
    let directory = Path::new(&args[1]);
    assert!(directory.is_dir());
    let mut project = Project::new([0x3f; 32], "org.test.studio-fixture", "Projet Studio").unwrap();
    project.revision = 7;
    project.version = 4;
    let source = digest(&codec::encode(&project).unwrap());
    let program = Program::compile(project.clone()).unwrap().encode().unwrap();
    let mut vault = Vault::default();
    let key = vault.generate(Usage::MlDsa65Private).unwrap();
    for (name, architecture, other) in [
        ("arm.gapp", ExecutableArchitecture::Aarch64, false),
        ("x86.gapp", ExecutableArchitecture::X86_64, false),
        ("other-project.gapp", ExecutableArchitecture::X86_64, true),
    ] {
        let image = if args.len() == 4 {
            std::fs::read(
                &args[if architecture == ExecutableArchitecture::Aarch64 {
                    2
                } else {
                    3
                }],
            )
            .unwrap()
        } else {
            let mut image = elf::valid();
            image[18..20].copy_from_slice(&(architecture as u16).to_le_bytes());
            image
        };
        let manifest = AppManifest {
            bundle: project.bundle,
            name: project.name,
            description: Text::EMPTY,
            version: project.version,
            abi: PROJECT_ABI_VERSION,
            permissions: project.permissions(),
            data_schema: 1,
            icon_color: 0x123456,
            fields: [None; FIELD_CAPACITY],
            integration: None,
            target: Some(ExecutableTarget {
                architecture,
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
        let selected = if other {
            let mut other = project.clone();
            other.id[0] ^= 1;
            Program::compile(other).unwrap().encode().unwrap()
        } else {
            program.clone()
        };
        let bytes =
            gen_package::sign_with_program(&manifest, &image, &selected, &vault, key).unwrap();
        write(directory, name, &bytes);
    }
    let json = format!(
        "{{\"schema\":\"ogen-project-metadata:1\",\"project\":\"{}\",\"revision\":\"{}\",\"sourceDigest\":\"{}\",\"programDigest\":\"{}\"}}",
        hex(&project.id),
        project.revision,
        hex(&source),
        hex(&digest(&program))
    );
    write(directory, "metadata.json", json.as_bytes());
}
