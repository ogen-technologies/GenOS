//! Public transcripts produced by the real gen-node/Mongo/ML-DSA HTTP fixture.
//! No ticket, token, recovery secret or private key is part of this fixture.
use base64ct::{Base64, Encoding};
use gen_app_contract::{AppError, key_portfolio::EnrollmentState};
use gen_cloud::{
    hex,
    lifecycle::DeviceProposal,
    pairing::{Proposal, Review, Status},
};
use serde_json::{Value, json};
const ORIGIN: &str = "https://other-cloud.ogen.test";
fn wire(value: &Value) -> Vec<u8> {
    serde_json::to_vec(&json!({"code":200,"data":value})).unwrap()
}
fn fixture() -> Value {
    serde_json::from_slice(include_bytes!("fixtures/pairing.json")).unwrap()
}
fn id(text: &str) -> [u8; 32] {
    let mut out = [0; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).unwrap();
    }
    out
}
fn proposal(v: &Value) -> Proposal {
    let input = &v["input"];
    Proposal::new(
        DeviceProposal::new(
            Base64::decode_vec(input["publicKey"].as_str().unwrap()).unwrap(),
            Base64::decode_vec(input["receivingPublic"].as_str().unwrap()).unwrap(),
            input["label"].as_str().unwrap(),
            id(input["operationId"].as_str().unwrap()),
        )
        .unwrap(),
        input["address"].as_str().unwrap(),
        &[1; 32],
    )
    .unwrap()
}
#[test]
fn real_http_pairing_approval_requires_both_owned_key_packages_and_target_account() {
    let v = fixture();
    let expires = v["approved"]["expiresAt"].as_u64().unwrap();
    let now = expires - 60;
    let origin = v["challenge"]["audience"].as_str().unwrap();
    let offered = proposal(&v);
    let status = offered
        .status(&wire(&v["approved"]), origin, now, 1)
        .unwrap();
    let Status::Approved(review) = status else {
        panic!("approved");
    };
    assert_eq!(review.page.state, EnrollmentState::Review);
    assert_eq!(
        review.page.address.as_str(),
        v["input"]["address"].as_str().unwrap()
    );
    let own = id(v["input"]["deviceId"].as_str().unwrap());
    assert_eq!(review.page.device, own);
    for field in ["address", "deviceId"] {
        let mut bad = v["approved"].clone();
        bad[field] = json!(if field == "address" {
            "other@ogen-technologies.com".to_owned()
        } else {
            hex(&[4; 32])
        });
        assert!(offered.status(&wire(&bad), origin, now, 1).is_err());
    }
    let mut bad = v["approved"].clone();
    bad["approvalSignature"] = json!(Base64::encode_string(&vec![0; 3309]));
    assert!(matches!(
        offered.status(&wire(&bad), origin, now, 1),
        Err(AppError::Authentication)
    ));
    assert!(
        offered
            .status(&wire(&v["approved"]), ORIGIN, now, 1)
            .is_err(),
        "foreign configured origin must be rejected"
    );
    assert!(
        offered
            .status(&wire(&v["approved"]), origin, expires, 1)
            .is_err()
    );
    assert!(
        gen_cloud::pairing::completed(
            &wire(&v["complete"]),
            own,
            v["input"]["address"].as_str().unwrap(),
            review.account
        )
        .is_ok()
    );
    assert!(
        gen_cloud::pairing::completed(
            &wire(&v["complete"]),
            own,
            v["input"]["address"].as_str().unwrap(),
            [7; 32]
        )
        .is_err()
    );
}
#[test]
fn initial_proof_canonically_binds_ticket_digest_and_review_uses_current_approver() {
    let v = fixture();
    let offered = proposal(&v);
    let mut challenge = v["challenge"].clone();
    let origin = challenge["audience"].as_str().unwrap().to_owned();
    let expires = challenge["expiresAt"].as_u64().unwrap();
    let now = expires - 60;
    let encoded = Base64::decode_vec(challenge["message"].as_str().unwrap()).unwrap();
    let prefix = b"OGEN-CLOUD-PAIRING-1\n";
    let mut transcript: Value =
        serde_json::from_slice(encoded.strip_prefix(prefix).unwrap()).unwrap();
    assert!(
        offered
            .challenge(&wire(&challenge), &origin, now, 1)
            .is_err(),
        "fixture's ticket is deliberately not available to the test"
    );
    transcript["ticketHash"] = json!(hex(&gen_crypto::digest(&[1; 32])));
    let message = [
        prefix.as_slice(),
        serde_json::to_vec(&transcript).unwrap().as_slice(),
    ]
    .concat();
    challenge["message"] = json!(Base64::encode_string(&message));
    assert!(
        offered
            .challenge(&wire(&challenge), &origin, now, 1)
            .is_ok()
    );
    transcript["address"] = json!("other@ogen-technologies.com");
    challenge["message"] = json!(Base64::encode_string(
        &[
            prefix.as_slice(),
            serde_json::to_vec(&transcript).unwrap().as_slice()
        ]
        .concat()
    ));
    assert!(
        offered
            .challenge(&wire(&challenge), &origin, now, 1)
            .is_err()
    );
    let review = &v["review"];
    let trust = gen_cloud::lifecycle::EnrollmentTrust {
        audience: &origin,
        account: id(review["accountId"].as_str().unwrap()),
        approver: [8; 32],
        now: review["expiresAt"].as_u64().unwrap() - 60,
        epoch: 1,
    };
    assert!(
        Review::parse(
            &wire(review),
            review["code"].as_str().unwrap(),
            id(review["operationId"].as_str().unwrap()),
            trust
        )
        .is_err()
    );
}
