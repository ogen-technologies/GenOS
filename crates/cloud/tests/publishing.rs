use base64ct::{Base64, Encoding};
use gen_app_contract::{
    AppError, Text,
    authoring::{ports::ProjectRevision, publication::*},
};
use gen_cloud::{hex, publishing::*};
use serde_json::{Value, json};
const ORIGIN: &str = "https://store.ogen.test";
fn key() -> PublisherKey {
    PublisherKey {
        account: [1; 32],
        device: [2; 32],
        key_id: [3; 32],
        key_version: 1,
        public: vec![4; 1952],
        label: Text::literal("Éditeur \"OGEN\""),
        operation: [5; 32],
    }
}
fn challenge(k: &PublisherKey) -> Value {
    let fields = PublisherProofFields {
        account: k.account,
        device: k.device,
        key_id: k.key_id,
        key_version: k.key_version,
        publisher: gen_crypto::digest(&k.public),
        operation: k.operation,
        challenge: [6; 32],
        nonce: [7; 32],
        audience: Text::literal(ORIGIN),
        label: k.label,
        expires: 1120,
    };
    let proof = PublisherProof::new(fields).unwrap();
    let mut message = [0; PUBLISHER_PROOF_BYTES];
    let n = proof.encode(&mut message, 1000).unwrap();
    json!({"challengeId":hex(&[6;32]),"publisher":hex(&fields.publisher),"message":Base64::encode_string(&message[..n]),"expiresAt":1120,"audience":ORIGIN})
}
#[test]
fn publisher_codec_verifies_every_binding_and_uses_the_shared_canonical_transcript() {
    let k = key();
    let value = challenge(&k);
    let bytes = serde_json::to_vec(&value).unwrap();
    let c = k.challenge(&bytes, ORIGIN, 1000).unwrap();
    let mut expected = [0; PUBLISHER_PROOF_BYTES];
    let n = c.proof().encode(&mut expected, 1000).unwrap();
    assert_eq!(c.message(1000).unwrap(), &expected[..n]);
    assert!(
        k.challenge(&bytes, "https://foreign.ogen.test", 1000)
            .is_err()
    );
    assert!(k.challenge(&bytes, ORIGIN, 1120).is_err());
    let mut changed = value.clone();
    changed["publisher"] = json!(hex(&[8; 32]));
    assert!(
        k.challenge(&serde_json::to_vec(&changed).unwrap(), ORIGIN, 1000)
            .is_err()
    );
    let mut other = key();
    other.account = [8; 32];
    assert!(other.challenge(&bytes, ORIGIN, 1000).is_err());
    let mut signature = vec![9; 3309];
    assert!(c.complete(&mut signature, 1000).is_ok());
    assert!(signature.iter().all(|b| *b == 0));
    let mut signature = vec![9; 3309];
    assert!(c.complete(&mut signature, 1120).is_err());
    assert!(signature.iter().all(|b| *b == 0));
}
#[test]
fn grants_are_account_audience_key_version_and_scope_bound_and_tokens_remain_opaque() {
    let k = key();
    let token = GrantToken::new([8; 32]).unwrap();
    let request = grant_request(
        &token,
        gen_crypto::digest(&k.public),
        1,
        1300,
        &Operation::ALL,
    )
    .unwrap();
    let body: Value = serde_json::from_slice(&request).unwrap();
    assert_eq!(body["token"], hex(&[8; 32]));
    let value = json!({"schema":"ogen.store.publisher-grant.v1","grantId":hex(&token.id()),"epoch":1,"publisher":hex(&gen_crypto::digest(&k.public)),"keyVersion":1,"keyId":hex(&k.key_id),"publicKey":Base64::encode_string(&k.public),"account":hex(&k.account),"device":hex(&k.device),"audience":ORIGIN,"operations":["stage","submit","reconcile"],"expiresAt":1300});
    let grant = Grant::parse(
        &serde_json::to_vec(&value).unwrap(),
        &token,
        ORIGIN,
        &k,
        1000,
    )
    .unwrap();
    assert!(grant.permits(Operation::Submit, 1000));
    assert!(!grant.permits(Operation::Withdraw, 1000));
    assert!(!grant.permits(Operation::Submit, 1300));
    for (field, bad) in [
        ("epoch", json!(0)),
        ("operations", json!(["stage", "stage"])),
        ("operations", json!(["admin"])),
        ("account", json!(hex(&[9; 32]))),
        ("expiresAt", json!(1901)),
    ] {
        let mut v = value.clone();
        v[field] = bad;
        assert!(Grant::parse(&serde_json::to_vec(&v).unwrap(), &token, ORIGIN, &k, 1000).is_err());
    }
    assert!(GrantToken::new([0; 32]).is_err());
}
#[test]
fn publication_receipts_pin_the_complete_artifact_set_and_project_revision() {
    let project = ProjectRevision {
        project: [1; 32],
        source_digest: [2; 32],
        revision: 7,
    };
    let ids = vec![hex(&[3; 32]), hex(&[4; 32])];
    let set = gen_crypto::digest(&serde_json::to_vec(&ids).unwrap());
    let value = json!({"family":hex(&[5;32]),"setDigest":hex(&set),"revision":1,"state":"pending","artifacts":[{"artifact":ids[0]},{"artifact":ids[1]}]});
    let parsed = receipt(&serde_json::to_vec(&value).unwrap(), project, [3; 32], set).unwrap();
    assert_eq!(parsed.project, project);
    let mut changed = value.clone();
    changed["artifacts"][1]["artifact"] = json!(hex(&[6; 32]));
    assert!(
        receipt(
            &serde_json::to_vec(&changed).unwrap(),
            project,
            [3; 32],
            set
        )
        .is_err()
    );
    assert_eq!(submit([7; 32], &[[4; 32], [3; 32]]), Err(AppError::Invalid));
    assert_eq!(submit([7; 32], &[[3; 32], [3; 32]]), Err(AppError::Invalid));
}
