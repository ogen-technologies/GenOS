mod support;
use gen_app_contract::*;
use gen_crypto::{Usage, Vault};
use gen_package::*;
fn manifest() -> AppManifest {
    AppManifest {
        target: None,
        bundle: Text::literal("org.example.counter"),
        name: Text::literal("Compteur"),
        description: Text::EMPTY,
        version: 1,
        abi: 4,
        permissions: Permissions::NONE,
        data_schema: 1,
        icon_color: 0x85cbb5,
        fields: [None; FIELD_CAPACITY],
        integration: None,
    }
}
#[test]
fn signed_manifest_and_executable_are_indivisible() {
    let mut vault = Vault::default();
    let signer = vault.generate(Usage::MlDsa65Private).unwrap();
    let package = sign(&manifest(), &support::valid(), &vault, signer).unwrap();
    let verified = VerifiedPackage::verify(&package).unwrap();
    assert_eq!(verified.manifest(), &manifest());
    let mut other = manifest();
    other.version = 2;
    let update = sign(&other, &support::valid(), &vault, signer).unwrap();
    assert_eq!(
        verified.id(),
        VerifiedPackage::verify(&update).unwrap().id()
    );
    for at in [0, 8, 12, HEADER_BYTES, HEADER_BYTES + 20, package.len() - 1] {
        let mut bad = package.clone();
        bad[at] ^= 1;
        assert!(VerifiedPackage::verify(&bad).is_err());
    }
    for length in [0, 7, 15, 16, package.len() - 1] {
        assert!(VerifiedPackage::verify(&package[..length]).is_err());
    }
    let mut trailing = package.clone();
    trailing.push(0);
    assert!(VerifiedPackage::verify(&trailing).is_err());
    let other_signer = vault.generate(Usage::MlDsa65Private).unwrap();
    let alternate = sign(&manifest(), &support::valid(), &vault, other_signer).unwrap();
    assert_ne!(
        verified.id(),
        VerifiedPackage::verify(&alternate).unwrap().id()
    );
}
#[test]
fn noncanonical_manifest_and_unknown_permissions_are_rejected() {
    let mut bytes = encode_manifest(&manifest()).unwrap();
    assert_eq!(decode_manifest(&bytes).unwrap(), manifest());
    // Key 0, encoded with an unnecessarily wide integer representation.
    bytes.splice(1..2, [0x18, 0x00]);
    assert!(decode_manifest(&bytes).is_err());
    assert!(Permissions::from_bits(1 << 31).is_none());
}

#[test]
fn signed_extensions_preserve_legacy_packages_and_bind_actions_and_both_icons() {
    use gen_app_contract::{actions::*, icons::*};
    use std::sync::Arc;
    let mut legacy_manifest = manifest();
    legacy_manifest.abi = 3;
    let legacy = encode_manifest(&legacy_manifest).unwrap();
    assert_eq!(legacy[0], 0xaa);
    assert_eq!(&legacy[legacy.len() - 2..], &[9, 1]);
    let mut m = legacy_manifest;
    m.integration = Some(Arc::new(Integration {
        vectors: Vec::new(),
        actions: vec![Declaration {
            id: 7,
            key: Text::literal("increment"),
            title: Text::literal("Ajouter"),
            parameters: vec![Parameter {
                key: Text::literal("amount"),
                kind: ValueKind::Integer,
                required: true,
            }],
            permissions: Permissions::NONE,
            account_required: false,
            assistant_allowed: true,
            result: None,
        }],
        icons: Some(IconVariants {
            dark: SvgIcon::parse(include_str!("../../../user/counter/icons/dark.svg")).unwrap(),
            light: SvgIcon::parse(include_str!("../../../user/counter/icons/light.svg")).unwrap(),
        }),
    }));
    let mut old = m.clone();
    old.abi = 2;
    let legacy_extensions = encode_manifest(&old).unwrap();
    assert_eq!(decode_manifest(&legacy_extensions).unwrap(), old);
    assert!(legacy_extensions.windows(4).any(|b| b == [9, 2, 10, 0x82]));
    old.permissions = Permissions::NONE.with(Resource::DataShare);
    let action = &mut Arc::make_mut(old.integration.as_mut().unwrap()).actions[0];
    action.permissions = old.permissions;
    action.result = Some(ValueKind::Integer);
    assert!(
        encode_manifest(&old).is_err(),
        "ABI 2 cannot silently lose a result schema"
    );
    let bytes = encode_manifest(&m).unwrap();
    assert_eq!(bytes[0], 0xab);
    assert_eq!(decode_manifest(&bytes).unwrap(), m);
    let mut vault = Vault::default();
    let signer = vault.generate(Usage::MlDsa65Private).unwrap();
    let package = sign(&m, &support::valid(), &vault, signer).unwrap();
    let verified = VerifiedPackage::verify(&package).unwrap();
    assert_eq!(verified.manifest(), &m);
    for needle in [
        b"increment".as_slice(),
        b"#A8EAD6".as_slice(),
        b"#185E4D".as_slice(),
    ] {
        let mut tampered = package.clone();
        let at = tampered
            .windows(needle.len())
            .position(|b| b == needle)
            .unwrap();
        tampered[at + 1] ^= 1;
        assert!(VerifiedPackage::verify(&tampered).is_err());
    }
    let integration = Arc::make_mut(m.integration.as_mut().unwrap());
    integration.actions.push(integration.actions[0].clone());
    assert!(
        encode_manifest(&m).is_err(),
        "duplicate action identities rejected"
    );
    let integration = Arc::make_mut(m.integration.as_mut().unwrap());
    integration.actions.pop();
    integration.actions[0].permissions = Permissions::NONE.with(Resource::Microphone);
    assert!(
        encode_manifest(&m).is_err(),
        "action cannot add undeclared authority"
    );
}
#[test]
fn v2_resources_are_signed_owned_canonical_and_not_substitutable() {
    use gen_app_contract::{
        actions::Integration,
        vector::{AssetId, Declaration},
    };
    use std::sync::Arc;
    let compiled = include_bytes!("../../ui/assets/icons/system/power.ogv");
    let id = AssetId::new(1).unwrap();
    let mut m = manifest();
    m.integration = Some(Arc::new(Integration {
        vectors: vec![Declaration {
            id,
            name: Text::literal("power"),
            digest: gen_crypto::digest(compiled),
        }],
        ..Integration::default()
    }));
    let mut vault = Vault::default();
    let signer = vault.generate(Usage::MlDsa65Private).unwrap();
    let p = sign_with_resources(
        &m,
        &support::valid(),
        &[resources::Resource {
            id,
            bytes: compiled,
        }],
        &vault,
        signer,
    )
    .unwrap();
    assert_eq!(&p[..8], b"GAPP\0\x02\0\0");
    let v = VerifiedPackage::verify(&p).unwrap();
    assert_eq!(v.resources().get(id).unwrap().bytes, compiled);
    assert_eq!(v.resources().load().unwrap().len(), 1);
    let mut altered = p.clone();
    let at = altered.len() - 1;
    altered[at] ^= 1;
    assert!(VerifiedPackage::verify(&altered).is_err());
    let mut altered = p.clone();
    altered[16..20].copy_from_slice(&0u32.to_le_bytes());
    assert!(VerifiedPackage::verify(&altered).is_err());
    assert!(sign_with_resources(&m, &support::valid(), &[], &vault, signer).is_err());
    let wrong = AssetId::new(2).unwrap();
    assert!(
        sign_with_resources(
            &m,
            &support::valid(),
            &[resources::Resource {
                id: wrong,
                bytes: compiled
            }],
            &vault,
            signer
        )
        .is_err()
    );
    let mut old = m.clone();
    old.abi = 3;
    assert!(old.validate().is_err());
}

#[test]
fn abi5_signs_isa_and_viewport_without_changing_gapp_container() {
    let mut m = manifest();
    m.abi = 5;
    m.target = Some(ExecutableTarget {
        architecture: ExecutableArchitecture::X86_64,
        surfaces: SURFACE_WINDOWED,
        viewport: ViewportConstraints {
            min_width: 240,
            min_height: 220,
            max_width: 1600,
            max_height: 1000,
        },
        required_inputs: INPUT_POINTER | INPUT_KEYBOARD,
    });
    let canonical = encode_manifest(&m).unwrap();
    assert_eq!(canonical[0], 0xac);
    assert_eq!(decode_manifest(&canonical).unwrap(), m);
    let mut elf = support::valid();
    elf[18..20].copy_from_slice(&62u16.to_le_bytes());
    let mut vault = Vault::default();
    let signer = vault.generate(Usage::MlDsa65Private).unwrap();
    assert!(sign(&m, &support::valid(), &vault, signer).is_err());
    let package = sign(&m, &elf, &vault, signer).unwrap();
    assert_eq!(&package[..8], MAGIC_V2);
    let p = VerifiedPackage::verify(&package).unwrap();
    assert!(p.compatible_with(
        ExecutableArchitecture::X86_64,
        SURFACE_WINDOWED,
        800,
        600,
        6
    ));
    assert!(!p.compatible_with(
        ExecutableArchitecture::Aarch64,
        SURFACE_WINDOWED,
        800,
        600,
        6
    ));
    assert!(!p.compatible_with(ExecutableArchitecture::X86_64, SURFACE_COMPACT, 800, 600, 6));
    assert!(!p.compatible_with(
        ExecutableArchitecture::X86_64,
        SURFACE_WINDOWED,
        200,
        600,
        6
    ));
    assert!(!p.compatible_with(
        ExecutableArchitecture::X86_64,
        SURFACE_WINDOWED,
        800,
        600,
        2
    ));
    let mut missing = m.clone();
    missing.target = None;
    assert!(missing.validate().is_err());
    let mut legacy = m.clone();
    legacy.abi = 4;
    assert!(legacy.validate().is_err());
    let mut portrait = m;
    portrait.target.as_mut().unwrap().viewport.max_height = 1200;
    assert!(portrait.validate().is_ok());
}
