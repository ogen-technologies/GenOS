#[path = "../../package/tests/support/mod.rs"]
mod elf;
use gen_app_contract::{authoring::ports::ProjectRevision, *};
use gen_crypto::{Usage, Vault};
use gen_store::authoring::{Publication, ValidatedArtifact};
fn manifest(architecture: ExecutableArchitecture, version: u64) -> AppManifest {
    AppManifest {
        bundle: Text::literal("org.test.publication"),
        name: Text::literal("Publication"),
        description: Text::EMPTY,
        version,
        abi: 5,
        permissions: Permissions::NONE,
        data_schema: 1,
        icon_color: 0x123456,
        fields: [None; FIELD_CAPACITY],
        integration: None,
        target: Some(ExecutableTarget {
            architecture,
            surfaces: 3,
            viewport: ViewportConstraints {
                min_width: 240,
                min_height: 220,
                max_width: 1600,
                max_height: 1200,
            },
            required_inputs: 0,
        }),
    }
}
#[test]
fn existing_package_adapter_checks_both_signed_architectures_immutable_family_and_exact_confirmation()
 {
    let mut vault = Vault::default();
    let signer = vault.generate(Usage::MlDsa65Private).unwrap();
    let project = ProjectRevision {
        project: [8; 32],
        source_digest: [9; 32],
        revision: 1,
    };
    let arm = gen_package::sign(
        &manifest(ExecutableArchitecture::Aarch64, 1),
        &elf::valid(),
        &vault,
        signer,
    )
    .unwrap();
    let mut x86elf = elf::valid();
    x86elf[18..20].copy_from_slice(&62u16.to_le_bytes());
    let x86 = gen_package::sign(
        &manifest(ExecutableArchitecture::X86_64, 1),
        &x86elf,
        &vault,
        signer,
    )
    .unwrap();
    let a = ValidatedArtifact::inspect(project, &arm).unwrap();
    let b = ValidatedArtifact::inspect(project, &x86).unwrap();
    assert!(a.checks_bytes(&arm));
    assert!(!a.checks_bytes(&x86));
    let publication = Publication::new(a, Some(b)).unwrap();
    let names: Vec<_> = publication
        .artifacts()
        .map(|a| gen_store::hex(&a.artifact))
        .collect();
    assert!(names[0] < names[1]);
    assert_eq!(
        publication.set_digest(),
        gen_crypto::digest(&serde_json::to_vec(&names).unwrap())
    );
    assert!(publication.confirmed(publication.set_digest()).is_ok());
    assert_eq!(publication.confirmed([0; 32]), Err(AppError::Denied));
    assert_eq!(publication.build(), Err(AppError::Unsupported));
    assert!(
        Publication::new(
            ValidatedArtifact::inspect(project, &arm).unwrap(),
            Some(ValidatedArtifact::inspect(project, &arm).unwrap())
        )
        .is_err()
    );
    let newer = gen_package::sign(
        &manifest(ExecutableArchitecture::X86_64, 2),
        &x86elf,
        &vault,
        signer,
    )
    .unwrap();
    assert!(
        Publication::new(
            ValidatedArtifact::inspect(project, &arm).unwrap(),
            Some(ValidatedArtifact::inspect(project, &newer).unwrap())
        )
        .is_err()
    );
    let mut corrupted = arm.clone();
    let last = corrupted.len() - 1;
    corrupted[last] ^= 1;
    assert!(ValidatedArtifact::inspect(project, &corrupted).is_err());
}

#[test]
fn project_artifacts_bind_the_actual_canonical_source_and_revision_across_isa() {
    use gen_studio::{Project, codec, compile::Program};
    let mut document = Project::new([3; 32], "org.test.publication", "Publication").unwrap();
    document.revision = 7;
    document.version = 2;
    let project = ProjectRevision {
        project: document.id,
        revision: document.revision,
        source_digest: gen_crypto::digest(&codec::encode(&document).unwrap()),
    };
    let program = Program::compile(document).unwrap().encode().unwrap();
    assert_ne!(project.source_digest, gen_crypto::digest(&program));
    let mut vault = Vault::default();
    let signer = vault.generate(Usage::MlDsa65Private).unwrap();
    let mut arm_manifest = manifest(ExecutableArchitecture::Aarch64, 2);
    arm_manifest.abi = PROJECT_ABI_VERSION;
    let arm =
        gen_package::sign_with_program(&arm_manifest, &elf::valid(), &program, &vault, signer)
            .unwrap();
    let mut x86elf = elf::valid();
    x86elf[18..20].copy_from_slice(&62u16.to_le_bytes());
    let mut x86_manifest = arm_manifest;
    x86_manifest.target.as_mut().unwrap().architecture = ExecutableArchitecture::X86_64;
    let x86 =
        gen_package::sign_with_program(&x86_manifest, &x86elf, &program, &vault, signer).unwrap();
    for bytes in [&arm, &x86] {
        let artifact = ValidatedArtifact::inspect(project, bytes).unwrap();
        assert_eq!(artifact.facts().project, project);
        for field in 0..3 {
            let mut other = project;
            match field {
                0 => other.project[0] ^= 1,
                1 => other.revision += 1,
                _ => other.source_digest = gen_crypto::digest(&program),
            }
            assert!(matches!(
                ValidatedArtifact::inspect(other, bytes),
                Err(AppError::Invalid)
            ));
        }
    }
    let family = Publication::new(
        ValidatedArtifact::inspect(project, &arm).unwrap(),
        Some(ValidatedArtifact::inspect(project, &x86).unwrap()),
    )
    .unwrap();
    assert_eq!(family.artifacts().count(), 2);
    assert!(family.confirmed(family.set_digest()).is_ok());
}
