use base64ct::{Base64, Encoding};
use gen_app_contract::AppError;
use gen_cloud::{hex, signers};
use gen_crypto::{CLOUD_DEVICE_CONTEXT, Handle, RECOVERY_PROOF_CONTEXT, Usage, Vault, digest};
use serde_json::{Value, json};
const ORIGIN: &str = "https://cloud.ogen.test";
const ACCOUNT: [u8; 32] = [7; 32];
struct Fixture {
    vault: Vault,
    candidate: Handle,
    parent: Handle,
    public: Vec<u8>,
    parent_public: Vec<u8>,
    receiving: Vec<u8>,
    transcript: Value,
    recovery: bool,
}
impl Fixture {
    fn new(recovery: bool) -> Self {
        let mut vault = Vault::default();
        let candidate = vault.generate(Usage::MlDsa65Private).unwrap();
        let parent = vault.generate(Usage::MlDsa65Private).unwrap();
        let receiver = vault.generate(Usage::MlKem768Private).unwrap();
        let public = vault.public_key(candidate, Usage::MlDsa65Private).unwrap();
        let parent_public = vault.public_key(parent, Usage::MlDsa65Private).unwrap();
        let receiving = vault.public_key(receiver, Usage::MlKem768Private).unwrap();
        let mut transcript = json!({"schema":"ogen.device.enrollment.v2","audience":ORIGIN,
            "accountId":hex(&ACCOUNT),"approvingDeviceId":hex(&digest(&parent_public)),
            "operationId":hex(&[1;32]),"challengeId":hex(&[2;32]),"nonce":hex(&[3;32]),
            "expiresAt":1120,"deviceId":hex(&digest(&public)),"publicKeyDigest":hex(&digest(&public)),
            "receivingPublicDigest":hex(&digest(&receiving)),"receivingKeyVersion":1,"label":"Appareil approuvé"});
        if recovery {
            transcript
                .as_object_mut()
                .unwrap()
                .remove("approvingDeviceId");
            transcript["schema"] = json!("ogen.account.recovery.v2");
            transcript["recoveryEpoch"] = json!(2);
            transcript["kitDigest"] = json!(hex(&[8; 32]));
        }
        Self {
            vault,
            candidate,
            parent,
            public,
            parent_public,
            receiving,
            transcript,
            recovery,
        }
    }
    fn row(&self, transcript: &Value) -> Value {
        let prefix = if self.recovery {
            format!("OGEN-CLOUD-RECOVERY-2\n{ORIGIN}\n")
        } else {
            "OGEN-CLOUD-DEVICE-2\n".into()
        };
        let message = [
            prefix.as_bytes(),
            serde_json::to_vec(transcript).unwrap().as_slice(),
        ]
        .concat();
        let signature = self
            .vault
            .sign(self.candidate, &message, CLOUD_DEVICE_CONTEXT)
            .unwrap();
        let approving = self
            .vault
            .sign(
                self.parent,
                &message,
                if self.recovery {
                    RECOVERY_PROOF_CONTEXT
                } else {
                    CLOUD_DEVICE_CONTEXT
                },
            )
            .unwrap();
        let proof = if self.recovery {
            json!({"message":Base64::encode_string(&message),"deviceSignature":Base64::encode_string(&signature),"recoverySignature":Base64::encode_string(&approving),"epoch":2})
        } else {
            json!({"message":Base64::encode_string(&message),"newSignature":Base64::encode_string(&signature),"approvalSignature":Base64::encode_string(&approving),"approvingPublic":Base64::encode_string(&self.parent_public)})
        };
        let receiving_proof = self.receiving_proof(&self.receiving_transcript());
        json!({"deviceId":hex(&digest(&self.public)),"publicKey":Base64::encode_string(&self.public),
            "receivingPublic":Base64::encode_string(&self.receiving),"receivingKeyVersion":1,
            "epoch":3,"label":"Appareil approuvé","active":true,"current":false,
            "approval":if self.recovery {Value::Null}else{proof.clone()},"recoveryApproval":if self.recovery{proof}else{Value::Null},"receivingProof":receiving_proof})
    }
    fn receiving_transcript(&self) -> Value {
        json!({"schema":"ogen.device.receiver.v1","audience":ORIGIN,"accountId":hex(&ACCOUNT),
            "deviceId":hex(&digest(&self.public)),"deviceEpoch":3,"operationId":hex(&[1;32]),
            "receivingPublicDigest":hex(&digest(&self.receiving)),"receivingKeyVersion":1,"usage":"portfolio.receive"})
    }
    fn receiving_proof(&self, value: &Value) -> Value {
        let message = [
            b"OGEN-CLOUD-RECEIVER-1\n".as_slice(),
            serde_json::to_vec(value).unwrap().as_slice(),
        ]
        .concat();
        let signature = self
            .vault
            .sign(self.candidate, &message, CLOUD_DEVICE_CONTEXT)
            .unwrap();
        json!({"message":Base64::encode_string(&message),"signature":Base64::encode_string(&signature)})
    }
}

#[test]
fn a_founder_receiver_requires_its_own_current_epoch_and_usage_bound_attestation() {
    let fixture = Fixture::new(false);
    let mut row = fixture.row(&fixture.transcript);
    row["approval"] = Value::Null;
    let parsed = page(row.clone());
    let package = parsed.items[0].as_ref().unwrap();
    assert_eq!(
        package.admit(ACCOUNT, ORIGIN, &fixture.parent_public),
        Err(AppError::Denied),
        "the receiver proof cannot appoint a signing anchor"
    );
    assert_eq!(
        package
            .verify_receiving_binding(ACCOUNT, ORIGIN)
            .unwrap()
            .public,
        fixture.receiving
    );
    for (name, value) in [
        ("deviceEpoch", json!(2)),
        ("accountId", json!(hex(&[9; 32]))),
        ("deviceId", json!(hex(&[9; 32]))),
        ("receivingPublicDigest", json!(hex(&[9; 32]))),
        ("receivingKeyVersion", json!(2)),
        ("usage", json!("push.receive")),
        ("audience", json!("https://foreign.ogen.test")),
    ] {
        let mut transcript = fixture.receiving_transcript();
        transcript[name] = value;
        let mut bad = row.clone();
        bad["receivingProof"] = fixture.receiving_proof(&transcript);
        let parsed = page(bad);
        assert!(
            parsed.items[0]
                .as_ref()
                .unwrap()
                .verify_receiving_binding(ACCOUNT, ORIGIN)
                .is_err(),
            "valid profile signature does not authorize a substituted {name}"
        );
    }
    let mut inactive = row.clone();
    inactive["active"] = json!(false);
    assert!(
        page(inactive).items[0]
            .as_ref()
            .unwrap()
            .verify_receiving_binding(ACCOUNT, ORIGIN)
            .is_err()
    );
    let mut old = row.clone();
    old["epoch"] = json!(4);
    assert!(
        page(old).items[0]
            .as_ref()
            .unwrap()
            .verify_receiving_binding(ACCOUNT, ORIGIN)
            .is_err()
    );
    let mut unproven = row;
    unproven["receivingProof"] = Value::Null;
    assert!(
        page(unproven).items[0]
            .as_ref()
            .unwrap()
            .verify_receiving_binding(ACCOUNT, ORIGIN)
            .is_err()
    );
}
fn page(row: Value) -> signers::Page {
    signers::parse(
        &serde_json::to_vec(&json!({"code":200,"data":{"items":[row],"next":null}})).unwrap(),
    )
    .unwrap()
}
#[test]
fn both_signatures_and_all_public_material_bindings_are_required_for_device_and_recovery_history() {
    for recovery in [false, true] {
        let fixture = Fixture::new(recovery);
        let parsed = page(fixture.row(&fixture.transcript));
        let package = parsed.items[0].as_ref().unwrap();
        assert_eq!(
            package
                .admit(ACCOUNT, ORIGIN, &fixture.parent_public)
                .unwrap(),
            fixture.public
        );
        assert_eq!(package.recipient().unwrap().public, fixture.receiving);
        assert_eq!(
            package
                .admitted_recipient(ACCOUNT, ORIGIN, &fixture.parent_public)
                .unwrap()
                .unwrap()
                .public,
            fixture.receiving
        );
        assert_eq!(
            package.approving_public(),
            (!recovery).then_some(fixture.parent_public.as_slice())
        );
        assert_eq!(
            package.admit([9; 32], ORIGIN, &fixture.parent_public),
            Err(AppError::Authentication)
        );
        assert_eq!(
            package.admit(ACCOUNT, "https://foreign.ogen.test", &fixture.parent_public),
            Err(AppError::Authentication)
        );
        assert_eq!(
            package.admit(ACCOUNT, ORIGIN, &fixture.public),
            Err(AppError::Authentication)
        );
        for (name, value) in [
            ("accountId", json!(hex(&[9; 32]))),
            ("deviceId", json!(hex(&[9; 32]))),
            ("publicKeyDigest", json!(hex(&[9; 32]))),
            ("receivingPublicDigest", json!(hex(&[9; 32]))),
            ("receivingKeyVersion", json!(2)),
            ("label", json!("Substitution")),
            ("audience", json!("https://foreign.ogen.test")),
            ("unexpected", json!(true)),
        ] {
            let mut transcript = fixture.transcript.clone();
            transcript[name] = value;
            let parsed = page(fixture.row(&transcript));
            assert!(
                parsed.items[0]
                    .as_ref()
                    .unwrap()
                    .admit(ACCOUNT, ORIGIN, &fixture.parent_public)
                    .is_err(),
                "valid signatures do not authorize a substituted {name}"
            );
        }
        let mut row = fixture.row(&fixture.transcript);
        let name = if recovery {
            "recoveryApproval"
        } else {
            "approval"
        };
        let field = if recovery {
            "recoverySignature"
        } else {
            "approvalSignature"
        };
        row[name][field] = json!(Base64::encode_string(&vec![0; 3309]));
        let parsed = page(row);
        assert_eq!(
            parsed.items[0]
                .as_ref()
                .unwrap()
                .admit(ACCOUNT, ORIGIN, &fixture.parent_public),
            Err(AppError::Authentication)
        );
    }
}
#[test]
fn historical_signer_admission_does_not_restore_a_revoked_device_or_missing_receiver() {
    let fixture = Fixture::new(false);
    let mut row = fixture.row(&fixture.transcript);
    row["active"] = json!(false);
    let parsed = page(row);
    let package = parsed.items[0].as_ref().unwrap();
    assert!(!package.active && !package.current);
    assert_eq!(package.epoch, 3);
    assert_eq!(
        package
            .admit(ACCOUNT, ORIGIN, &fixture.parent_public)
            .unwrap(),
        fixture.public
    );
    assert!(
        package
            .admitted_recipient(ACCOUNT, ORIGIN, &fixture.parent_public)
            .unwrap()
            .is_none()
    );
    let mut row = fixture.row(&fixture.transcript);
    row["receivingPublic"] = Value::Null;
    row["receivingKeyVersion"] = Value::Null;
    let parsed = page(row);
    let package = parsed.items[0].as_ref().unwrap();
    assert!(package.recipient().is_none());
    assert_eq!(
        package
            .admit(ACCOUNT, ORIGIN, &fixture.parent_public)
            .unwrap(),
        fixture.public
    );
    assert!(
        package
            .admitted_recipient(ACCOUNT, ORIGIN, &fixture.parent_public)
            .unwrap()
            .is_none()
    );
    let mut row = fixture.row(&fixture.transcript);
    row["approval"] = Value::Null;
    let parsed = page(row);
    assert_eq!(
        parsed.items[0]
            .as_ref()
            .unwrap()
            .admit(ACCOUNT, ORIGIN, &fixture.public),
        Err(AppError::Denied),
        "the network cannot appoint its own root signer"
    );
}
#[test]
fn page_limits_canonical_proof_shape_key_sizes_and_cursors_fail_closed() {
    let fixture = Fixture::new(false);
    let row = fixture.row(&fixture.transcript);
    let encode = |items: Value, next: Value| {
        serde_json::to_vec(&json!({"items":items,"next":next})).unwrap()
    };
    assert!(matches!(
        signers::parse(&encode(
            json!([row.clone(), row.clone(), row.clone()]),
            Value::Null
        )),
        Err(AppError::Capacity)
    ));
    assert!(signers::parse(&encode(json!([row.clone(), row.clone()]), Value::Null)).is_err());
    assert!(
        signers::parse(&encode(
            json!([row.clone()]),
            json!(hex(&digest(&fixture.public)))
        ))
        .is_err()
    );
    for field in ["newSignature", "approvalSignature"] {
        let mut bad = row.clone();
        bad["approval"][field] = json!(Base64::encode_string(&vec![0; 3308]));
        assert!(signers::parse(&encode(json!([bad]), Value::Null)).is_err());
    }
    for (field, value) in [
        ("deviceId", json!(hex(&[9; 32]))),
        ("epoch", json!(0)),
        ("publicKey", json!(Base64::encode_string(&vec![0; 1951]))),
        (
            "receivingPublic",
            json!(Base64::encode_string(&vec![255; 1184])),
        ),
        ("active", json!(1)),
    ] {
        let mut bad = row.clone();
        bad[field] = value;
        assert!(signers::parse(&encode(json!([bad]), Value::Null)).is_err());
    }
    let mut bad = row;
    bad["approval"]["message"] = json!(Base64::encode_string(
        &[
            b"OGEN-CLOUD-DEVICE-2\n ".as_slice(),
            serde_json::to_vec(&fixture.transcript).unwrap().as_slice()
        ]
        .concat()
    ));
    let parsed = page(bad);
    assert!(
        parsed.items[0]
            .as_ref()
            .unwrap()
            .admit(ACCOUNT, ORIGIN, &fixture.parent_public)
            .is_err()
    );
    assert!(matches!(
        signers::parse(&vec![0; gen_cloud::wallet::RESPONSE_BYTES + 1]),
        Err(AppError::Capacity)
    ));
}
