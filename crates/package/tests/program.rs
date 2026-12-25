mod support;
use gen_app_contract::*;
use gen_crypto::{PACKAGE_SIGNING_CONTEXT, Usage, Vault, digest};
use gen_package::*;
use gen_studio::{Project, compile::Program};

fn project() -> Project {
    Project::new([3; 32], "org.test.project", "Projet").unwrap()
}
fn manifest(project: &Project, architecture: ExecutableArchitecture) -> AppManifest {
    AppManifest {
        bundle: project.bundle,
        name: project.name,
        description: Text::EMPTY,
        version: project.version,
        abi: PROJECT_ABI_VERSION,
        permissions: project.permissions(),
        data_schema: 1,
        icon_color: 0x123456,
        fields: [None; FIELD_CAPACITY],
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
        integration: None,
    }
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn frozen_gapp1_and_gapp2_remain_byte_identical_and_have_no_program() {
    for (bytes, expected, abi, header) in [
        (
            include_bytes!("fixtures/legacy-v1.gapp").as_slice(),
            "56bb79164f0c3cc638db9e6e1f8d607ad859e7f7a9f09c9804a4c8eae687a0e3",
            2,
            HEADER_BYTES,
        ),
        (
            include_bytes!("fixtures/legacy-v2.gapp").as_slice(),
            "abef4167fea61b170c210677c56b1171195709575eba157d45084c39a5f98510",
            4,
            HEADER_V2_BYTES,
        ),
    ] {
        assert_eq!(hex(&digest(bytes)), expected);
        let package = VerifiedPackage::verify(bytes).unwrap();
        assert_eq!(package.manifest().abi, abi);
        assert!(package.program().is_none());
        let parts = PackageParts::parse(bytes).unwrap();
        assert!(parts.program.is_none());
        assert_eq!(encode_manifest(&parts.manifest).unwrap(), parts.encoded);
        assert_eq!(parts.encoded.as_ptr(), bytes[header..].as_ptr());
        let mut transcript = bytes[..header].to_vec();
        transcript.extend_from_slice(parts.encoded);
        transcript.extend_from_slice(&digest(parts.elf));
        if header == HEADER_V2_BYTES {
            let resource_at =
                header + parts.encoded.len() + PUBLIC_KEY_BYTES + SIGNATURE_BYTES + parts.elf.len();
            transcript.extend_from_slice(&digest(&bytes[resource_at..]));
        }
        assert!(
            Vault::verify(
                parts.public,
                &transcript,
                PACKAGE_SIGNING_CONTEXT,
                parts.signature,
            )
            .unwrap()
        );
    }
}

#[test]
fn gapp3_signs_the_program_header_resources_manifest_and_actual_isa() {
    let project = project();
    let program = Program::compile(project.clone()).unwrap().encode().unwrap();
    let mut vault = Vault::default();
    let signer = vault.generate(Usage::MlDsa65Private).unwrap();
    let arm = support::valid();
    let mut x86 = arm.clone();
    x86[18..20].copy_from_slice(&62u16.to_le_bytes());
    for (architecture, elf) in [
        (ExecutableArchitecture::Aarch64, &arm),
        (ExecutableArchitecture::X86_64, &x86),
    ] {
        let m = manifest(&project, architecture);
        let bytes = sign_with_program(&m, elf, &program, &vault, signer).unwrap();
        assert_eq!(&bytes[..8], MAGIC_V3);
        assert_eq!(
            u32::from_le_bytes(bytes[20..24].try_into().unwrap()) as usize,
            program.len()
        );
        let verified = VerifiedPackage::verify(&bytes).unwrap();
        assert_eq!(verified.program(), Some(program.as_slice()));
        assert_eq!(verified.elf(), elf);
        assert_eq!(verified.manifest(), &m);
        let parts = PackageParts::parse(&bytes).unwrap();
        let program_at = bytes.len() - program.len();
        let mut tampered = bytes.clone();
        tampered[program_at + 8] ^= 1; // A different, still valid project identity.
        assert!(PackageParts::parse(&tampered).is_ok());
        assert!(matches!(
            VerifiedPackage::verify(&tampered),
            Err(AppError::InvalidSignature)
        ));

        let mut old_transcript = bytes[..HEADER_V3_BYTES].to_vec();
        old_transcript.extend_from_slice(parts.encoded);
        old_transcript.extend_from_slice(&digest(elf));
        let resource_at =
            HEADER_V3_BYTES + parts.encoded.len() + PUBLIC_KEY_BYTES + SIGNATURE_BYTES + elf.len();
        old_transcript.extend_from_slice(&digest(&bytes[resource_at..program_at]));
        let old_signature = vault
            .sign(signer, &old_transcript, PACKAGE_SIGNING_CONTEXT)
            .unwrap();
        let signature_at = HEADER_V3_BYTES + parts.encoded.len() + PUBLIC_KEY_BYTES;
        let mut missing_program_digest = bytes.clone();
        missing_program_digest[signature_at..signature_at + SIGNATURE_BYTES]
            .copy_from_slice(&old_signature);
        assert!(matches!(
            VerifiedPackage::verify(&missing_program_digest),
            Err(AppError::InvalidSignature)
        ));
        for at in [0, 8, 12, 16, 20, bytes.len() - 1] {
            let mut bad = bytes.clone();
            bad[at] ^= 1;
            assert!(VerifiedPackage::verify(&bad).is_err());
        }
        assert!(VerifiedPackage::verify(&bytes[..bytes.len() - 1]).is_err());
        let mut trailing = bytes;
        trailing.push(0);
        assert!(VerifiedPackage::verify(&trailing).is_err());
    }
    assert!(
        sign_with_program(
            &manifest(&project, ExecutableArchitecture::X86_64),
            &arm,
            &program,
            &vault,
            signer
        )
        .is_err()
    );
}

#[test]
fn project_identity_permissions_abi_and_capacity_cannot_drift_from_the_manifest() {
    let project = project();
    let program = Program::compile(project.clone()).unwrap().encode().unwrap();
    let m = manifest(&project, ExecutableArchitecture::Aarch64);
    let elf = support::valid();
    let mut vault = Vault::default();
    let signer = vault.generate(Usage::MlDsa65Private).unwrap();
    assert_eq!(ABI_VERSION, 5);
    assert!(supported_abi(PROJECT_ABI_VERSION));
    assert!(sign(&m, &elf, &vault, signer).is_err());
    assert!(sign_with_resources(&m, &elf, &[], &vault, signer).is_err());
    for field in 0..6 {
        let mut other = m.clone();
        match field {
            0 => other.bundle = Text::literal("org.test.other"),
            1 => other.name = Text::literal("Autre projet"),
            2 => other.version += 1,
            3 => other.permissions = other.permissions.with(Resource::Internet),
            4 => other.bundle = Text::literal("os.project"),
            _ => other.abi = 5,
        }
        assert!(sign_with_program(&other, &elf, &program, &vault, signer).is_err());
    }
    assert!(matches!(
        sign_with_program(&m, &elf, &[], &vault, signer),
        Err(AppError::Capacity)
    ));
    assert!(matches!(
        sign_with_program(&m, &elf, &vec![0; PROGRAM_LIMIT + 1], &vault, signer),
        Err(AppError::Capacity)
    ));
    let mut invalid = program.clone();
    invalid[0] ^= 1;
    assert!(sign_with_program(&m, &elf, &invalid, &vault, signer).is_err());
    let mut too_large = sign_with_program(&m, &elf, &program, &vault, signer).unwrap();
    too_large[20..24].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        PackageParts::parse(&too_large),
        Err(AppError::Capacity)
    ));

    // CBOR6 has the exact CBOR5 field layout, with only the ABI/format opt-in.
    let encoded6 = encode_manifest(&m).unwrap();
    let mut native = m;
    native.abi = 5;
    let encoded5 = encode_manifest(&native).unwrap();
    assert_eq!(encoded6.len(), encoded5.len());
    let differing: Vec<_> = encoded5
        .iter()
        .zip(&encoded6)
        .filter(|(a, b)| a != b)
        .collect();
    assert_eq!(differing, vec![(&5, &6), (&5, &6)]);
    assert_eq!(decode_manifest(&encoded6).unwrap().abi, PROJECT_ABI_VERSION);
    let mut mixed = encoded6;
    let at = mixed.windows(2).position(|v| v == [9, 6]).unwrap();
    mixed[at + 1] = 5;
    assert!(decode_manifest(&mixed).is_err());
}

#[test]
fn project_and_vector_resources_are_both_signed_and_independently_available() {
    use gen_app_contract::{
        actions::Integration,
        vector::{AssetId, Declaration},
    };
    use std::sync::Arc;
    let project = project();
    let program = Program::compile(project.clone()).unwrap().encode().unwrap();
    let mut m = manifest(&project, ExecutableArchitecture::Aarch64);
    let bytes = include_bytes!("../../ui/assets/icons/system/power.ogv");
    let id = AssetId::new(1).unwrap();
    m.integration = Some(Arc::new(Integration {
        vectors: vec![Declaration {
            id,
            name: Text::literal("power"),
            digest: digest(bytes),
        }],
        ..Integration::default()
    }));
    let mut vault = Vault::default();
    let signer = vault.generate(Usage::MlDsa65Private).unwrap();
    assert!(sign_with_program(&m, &support::valid(), &program, &vault, signer).is_err());
    let package = sign_with_program_and_resources(
        &m,
        &support::valid(),
        &[resources::Resource { id, bytes }],
        &program,
        &vault,
        signer,
    )
    .unwrap();
    let verified = VerifiedPackage::verify(&package).unwrap();
    assert_eq!(verified.program(), Some(program.as_slice()));
    assert_eq!(verified.resources().get(id).unwrap().bytes, bytes);
    let mut altered = package.clone();
    let at = altered.len() - program.len() - 1;
    altered[at] ^= 1;
    assert!(VerifiedPackage::verify(&altered).is_err());
}

#[test]
fn supervisor_signing_port_receives_only_the_validated_complete_package_transcript() {
    struct Signer<'a> {
        vault: &'a Vault,
        handle: gen_crypto::Handle,
        context: &'a [u8],
        calls: usize,
        transcript: Vec<u8>,
    }
    impl PackageSigner for Signer<'_> {
        fn public_key(&mut self) -> Result<Vec<u8>, AppError> {
            self.vault
                .public_key(self.handle, Usage::MlDsa65Private)
                .map_err(|_| AppError::Authentication)
        }
        fn sign_package_transcript(&mut self, bytes: &[u8]) -> Result<Vec<u8>, AppError> {
            self.calls += 1;
            self.transcript = bytes.to_vec();
            self.vault
                .sign(self.handle, bytes, self.context)
                .map_err(|_| AppError::Authentication)
        }
    }
    let project = project();
    let m = manifest(&project, ExecutableArchitecture::Aarch64);
    let program = Program::compile(project).unwrap().encode().unwrap();
    let image = support::valid();
    let mut vault = Vault::default();
    let handle = vault.generate(Usage::MlDsa65Private).unwrap();
    let mut signer = Signer {
        vault: &vault,
        handle,
        context: PACKAGE_SIGNING_CONTEXT,
        calls: 0,
        transcript: vec![],
    };
    let mut other = m.clone();
    other.permissions = Permissions::NONE.with(Resource::Internet);
    assert!(sign_with_program_using_signer(&other, &image, &program, &mut signer).is_err());
    assert_eq!(signer.calls, 0);
    let bytes = sign_with_program_using_signer(&m, &image, &program, &mut signer).unwrap();
    assert_eq!(signer.calls, 1);
    assert_eq!(&signer.transcript[..8], MAGIC_V3);
    let at = signer.transcript.len() - 96;
    assert_eq!(&signer.transcript[at..at + 32], &digest(&image));
    assert_eq!(&signer.transcript[at + 32..at + 64], &digest(&[0; 4]));
    assert_eq!(&signer.transcript[at + 64..], &digest(&program));
    assert!(VerifiedPackage::verify(&bytes).is_ok());
    signer.context = b"ogen.wrong-package-context";
    assert!(matches!(
        sign_with_program_using_signer(&m, &image, &program, &mut signer),
        Err(AppError::InvalidSignature)
    ));
}
