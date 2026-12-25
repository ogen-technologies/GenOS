//! Deterministic hooks exist only in this test executable, never in the AAR/JNI API.
#![allow(deprecated)]
use gen_cypher::vault::Vault;
use ml_dsa::{ExpandedSigningKey, Keypair, MlDsa65, Signature, SigningKey, VerifyingKey};
use ml_kem::{
    Decapsulate, DecapsulationKey768, EncapsulationKey768, ExpandedKeyEncoding, KeyExport,
    TryKeyInit,
};
use serde_json::Value;

fn bytes(test: &Value, key: &str) -> Vec<u8> {
    hex::decode(test[key].as_str().expect(key)).unwrap()
}
fn groups(json: &str) -> Vec<Value> {
    serde_json::from_str::<Value>(json).unwrap()["testGroups"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn nist_ml_kem_768_keygen_25() {
    let mut count = 0;
    for group in groups(include_str!("vectors/nist/ML-KEM-keyGen-FIPS203.json")) {
        for t in group["tests"].as_array().unwrap() {
            let seed = [bytes(t, "d"), bytes(t, "z")].concat();
            let key = DecapsulationKey768::from_seed(seed.as_slice().try_into().unwrap());
            assert_eq!(
                key.encapsulation_key().to_bytes().as_slice(),
                bytes(t, "ek"),
                "tcId {}",
                t["tcId"]
            );
            assert_eq!(key.to_expanded_bytes().as_slice(), bytes(t, "dk"));
            count += 1;
        }
    }
    assert_eq!(count, 25);
}

#[test]
fn nist_ml_kem_768_encap_decap_key_checks_55() {
    let mut count = 0;
    for group in groups(include_str!("vectors/nist/ML-KEM-encapDecap-FIPS203.json")) {
        for t in group["tests"].as_array().unwrap() {
            match group["function"].as_str().unwrap() {
                "encapsulation" => {
                    let key = EncapsulationKey768::new_from_slice(&bytes(t, "ek")).unwrap();
                    let (ct, ss) = key
                        .encapsulate_deterministic(&bytes(t, "m").as_slice().try_into().unwrap());
                    assert_eq!(ct.as_slice(), bytes(t, "c"));
                    assert_eq!(ss.as_slice(), bytes(t, "k"));
                }
                "decapsulation" => {
                    let key = DecapsulationKey768::from_expanded_bytes(
                        &bytes(t, "dk").as_slice().try_into().unwrap(),
                    )
                    .unwrap();
                    assert_eq!(
                        key.decapsulate(&bytes(t, "c").as_slice().try_into().unwrap())
                            .as_slice(),
                        bytes(t, "k"),
                        "tcId {}",
                        t["tcId"]
                    );
                }
                "encapsulationKeyCheck" => assert_eq!(
                    Vault::validate_ml_kem_public_key(&bytes(t, "ek")).is_ok(),
                    t["testPassed"].as_bool().unwrap()
                ),
                "decapsulationKeyCheck" => assert_eq!(
                    DecapsulationKey768::from_expanded_bytes(
                        &bytes(t, "dk").as_slice().try_into().unwrap()
                    )
                    .is_ok(),
                    t["testPassed"].as_bool().unwrap()
                ),
                other => panic!("unsupported {other}"),
            }
            count += 1;
        }
    }
    assert_eq!(count, 55);
}

#[test]
fn nist_ml_dsa_65_keygen_25() {
    let mut count = 0;
    for group in groups(include_str!("vectors/nist/ML-DSA-keyGen-FIPS204.json")) {
        for t in group["tests"].as_array().unwrap() {
            let key =
                SigningKey::<MlDsa65>::from_seed(&bytes(t, "seed").as_slice().try_into().unwrap());
            assert_eq!(key.verifying_key().encode().as_slice(), bytes(t, "pk"));
            assert_eq!(key.expanded_key().to_expanded().as_slice(), bytes(t, "sk"));
            count += 1;
        }
    }
    assert_eq!(count, 25);
}

#[test]
fn nist_ml_dsa_65_siggen_pure_and_internal_60() {
    let mut count = 0;
    for group in groups(include_str!("vectors/nist/ML-DSA-sigGen-FIPS204.json")) {
        for t in group["tests"].as_array().unwrap() {
            let key = ExpandedSigningKey::<MlDsa65>::from_expanded(
                &bytes(t, "sk").as_slice().try_into().unwrap(),
            );
            let message = bytes(t, "message");
            let rnd = if group["deterministic"] == true {
                vec![0; 32]
            } else {
                bytes(t, "rnd")
            };
            let signature = if group["signatureInterface"] == "external" {
                let ctx = bytes(t, "context");
                key.sign_internal(
                    &[&[0, u8::try_from(ctx.len()).unwrap()], &ctx, &message],
                    &rnd.as_slice().try_into().unwrap(),
                )
            } else {
                key.sign_internal(&[&message], &rnd.as_slice().try_into().unwrap())
            };
            assert_eq!(
                signature.encode().as_slice(),
                bytes(t, "signature"),
                "tcId {}",
                t["tcId"]
            );
            count += 1;
        }
    }
    assert_eq!(count, 60);
}

#[test]
fn nist_ml_dsa_65_sigver_pure_and_internal_30() {
    let mut count = 0;
    for group in groups(include_str!("vectors/nist/ML-DSA-sigVer-FIPS204.json")) {
        for t in group["tests"].as_array().unwrap() {
            let public = bytes(t, "pk");
            let message = bytes(t, "message");
            let sig = bytes(t, "signature");
            let valid = if group["signatureInterface"] == "external" {
                Vault::verify(&public, &message, &bytes(t, "context"), &sig).unwrap()
            } else {
                let vk = VerifyingKey::<MlDsa65>::decode(&public.as_slice().try_into().unwrap());
                Signature::try_from(sig.as_slice())
                    .is_ok_and(|sig| vk.verify_internal(&message, &sig))
            };
            assert_eq!(
                valid,
                t["testPassed"].as_bool().unwrap(),
                "tcId {}",
                t["tcId"]
            );
            count += 1;
        }
    }
    assert_eq!(count, 30);
}
