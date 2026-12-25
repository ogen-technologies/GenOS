//! Freeze the new authenticated wire contract and reject genuine pre-migration ciphertexts.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use gen_cypher::{FileCipher, FileOptions, GenCypher, SUITE_ID, SymmetricOptions, VERSION};
use serde_json::Value;

#[test]
fn xgen_v3_messages_and_files_reject_pre_migration_ciphertexts() {
    assert_eq!(VERSION, 3);
    assert_eq!(SUITE_ID, 0x0309);
    assert_eq!(FileCipher::SYMMETRIC_VERSION, VERSION);
    assert_eq!(FileCipher::SYMMETRIC_SUITE_ID, SUITE_ID);
    let fixture: Value = serde_json::from_str(include_str!("vectors/previous-xgen.json")).unwrap();
    assert_ne!(
        fixture["previousVersion"].as_u64().unwrap(),
        u64::from(VERSION)
    );
    for case in fixture["cases"].as_array().unwrap() {
        let bytes = |name: &str| hex::decode(case[name].as_str().unwrap()).unwrap();
        let master = bytes("master");
        let salt = bytes("salt");
        let static_aad = bytes("aadStatic");
        let aad = bytes("aad");
        let plaintext = bytes("plaintext");
        let cipher = GenCypher::new(
            &master,
            &[],
            SymmetricOptions {
                salt: Some(&salt),
                pepper: None,
                aad_static: Some(&static_aad),
            },
        )
        .unwrap();
        assert!(cipher.decode(&bytes("envelope"), Some(&aad)).is_err());
        let envelope = cipher.encode(&plaintext, Some(&aad)).unwrap();
        assert_eq!(cipher.decode(&envelope, Some(&aad)).unwrap(), plaintext);
        let file = FileCipher::new(&cipher);
        let options = FileOptions {
            chunk_size: 64,
            aad: Some(&aad),
            ..FileOptions::default()
        };
        assert!(file.decode_bytes(&bytes("file"), options).is_err());
        let encoded = file.encode_v3_bytes(&plaintext, options).unwrap();
        assert_eq!(&encoded[..8], b"XGF3\x03\x03\x03\x09");
        assert_eq!(file.decode_bytes(&encoded, options).unwrap(), plaintext);
    }
}

#[test]
fn xgen_v3_rejects_xgf2_in_every_decode_mode() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../__test__/fixtures/before-v3.json")).unwrap();
    let old = &fixture["file"];
    let master = hex::decode(old["master"].as_str().unwrap()).unwrap();
    let aad = hex::decode(old["aad"].as_str().unwrap()).unwrap();
    let encoded = STANDARD.decode(old["envelope"].as_str().unwrap()).unwrap();
    let cipher = GenCypher::new(&master, &[], SymmetricOptions::default()).unwrap();
    let files = FileCipher::new(&cipher);
    for decode_format in [
        gen_cypher::DecodeFormat::V3,
        gen_cypher::DecodeFormat::Auto,
        gen_cypher::DecodeFormat::LegacyV1,
    ] {
        let options = FileOptions {
            aad: Some(&aad),
            decode_format,
            ..FileOptions::default()
        };
        assert!(files.decode_bytes(&encoded, options).is_err());
    }
}

#[test]
fn suite_0309_rejects_previous_suite_file_and_wrapping() {
    for source in [
        include_str!("../../__test__/fixtures/before-suite-0302.json"),
        include_str!("../../__test__/fixtures/before-suite-0303.json"),
        include_str!("../../__test__/fixtures/before-suite-0304.json"),
        include_str!("../../__test__/fixtures/before-suite-0305.json"),
        include_str!("../../__test__/fixtures/before-suite-0306.json"),
        include_str!("../../__test__/fixtures/before-suite-0307.json"),
        include_str!("../../__test__/fixtures/before-suite-0308.json"),
        include_str!("../../__test__/fixtures/before-suite-0309.json"),
    ] {
        let fixture: Value = serde_json::from_str(source).unwrap();
        let old = &fixture["file"];
        let master = hex::decode(old["master"].as_str().unwrap()).unwrap();
        let aad = hex::decode(old["aad"].as_str().unwrap()).unwrap();
        let encoded = STANDARD.decode(old["envelope"].as_str().unwrap()).unwrap();
        let cipher = GenCypher::new(&master, &[], SymmetricOptions::default()).unwrap();
        for decode_format in [
            gen_cypher::DecodeFormat::V3,
            gen_cypher::DecodeFormat::Auto,
            gen_cypher::DecodeFormat::LegacyV1,
        ] {
            assert!(
                FileCipher::new(&cipher)
                    .decode_bytes(
                        &encoded,
                        FileOptions {
                            aad: Some(&aad),
                            decode_format,
                            ..FileOptions::default()
                        }
                    )
                    .is_err()
            );
        }
        for old in fixture["pq"].as_array().unwrap() {
            let envelope = STANDARD.decode(old["envelope"].as_str().unwrap()).unwrap();
            assert!(gen_cypher::inspect_wrapped_key(&envelope).is_err());
        }
    }
}

#[test]
fn suite_0309_keeps_rejecting_archived_v2_symmetric_envelopes() {
    let archive: Value =
        serde_json::from_str(include_str!("../../__test__/fixtures/symmetric-v2.json")).unwrap();
    for old in archive["cases"].as_array().unwrap() {
        let bytes = |name: &str| old[name].as_str().map(|s| hex::decode(s).unwrap());
        let master = bytes("master").unwrap();
        let subkeys: Vec<Vec<u8>> = old["subkeys"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| hex::decode(v.as_str().unwrap()).unwrap())
            .collect();
        let subkeys: Vec<&[u8]> = subkeys.iter().map(Vec::as_slice).collect();
        let salt = bytes("salt");
        let pepper = bytes("pepper");
        let aad_static = bytes("aadStatic");
        let aad = bytes("aad");
        let cipher = GenCypher::new(
            &master,
            &subkeys,
            SymmetricOptions {
                salt: salt.as_deref(),
                pepper: pepper.as_deref(),
                aad_static: aad_static.as_deref(),
            },
        )
        .unwrap();
        let envelope = STANDARD.decode(old["envelope"].as_str().unwrap()).unwrap();
        assert!(matches!(
            cipher.decode(&envelope, aad.as_deref()),
            Err(gen_cypher::Error::Authentication)
        ));
    }
}
