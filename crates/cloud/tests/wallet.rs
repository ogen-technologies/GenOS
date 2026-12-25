use gen_app_contract::{
    AppError,
    key_portfolio::{Algorithm, AuditPin},
};
use gen_cloud::wallet;
use serde_json::{Value, json};
fn fixtures() -> Value {
    serde_json::from_slice(include_bytes!(
        "../../../server/cloud/contracts/fixtures.json"
    ))
    .unwrap()
}
#[test]
fn node_key_metadata_and_canonical_audit_hash_match_rust_without_key_material_in_projection() {
    let fixture = fixtures();
    let page = wallet::page(&serde_json::to_vec(&fixture["listResponse"]).unwrap(), 0).unwrap();
    let gen_app_contract::key_portfolio::Page::Keys(ref keys) = page.page else {
        panic!("key page");
    };
    let key = keys.items[0].as_ref().unwrap();
    assert_eq!(key.algorithm, Algorithm::MlDsa65);
    assert_eq!(key.label.as_str(), "Signature personnelle");
    assert!(
        !key.importable,
        "historical metadata cannot silently authorize a portable read"
    );
    let pin = wallet::audit(
        &serde_json::to_vec(&fixture["auditResponse"]).unwrap(),
        AuditPin::default(),
    )
    .unwrap();
    assert_eq!(pin.hash, page.audit_head);
    assert_eq!(pin.revision, page.revision);
    assert_eq!(
        gen_cloud::hex(&pin.hash),
        fixture["auditHash"].as_str().unwrap()
    );
    assert!(matches!(
        wallet::page(&serde_json::to_vec(&fixture["listResponse"]).unwrap(), 2),
        Err(AppError::StaleInstance)
    ));
}
#[test]
fn altered_audit_and_history_replay_cannot_advance_a_retained_pin() {
    let fixture = fixtures();
    let bytes = serde_json::to_vec(&fixture["auditResponse"]).unwrap();
    let pin = wallet::audit(&bytes, AuditPin::default()).unwrap();
    assert_eq!(wallet::audit(&bytes, pin), Err(AppError::StaleInstance));
    for field in ["actor", "binding", "operationId"] {
        let mut value = fixture["auditResponse"].clone();
        value["data"]["items"][0][field] = json!(gen_cloud::hex(&[1; 32]));
        assert_eq!(
            wallet::audit(&serde_json::to_vec(&value).unwrap(), AuditPin::default()),
            Err(AppError::Authentication)
        );
    }
    let mut value = fixture["auditResponse"].clone();
    value["data"]["items"][0]["unknown"] = json!(1);
    assert_eq!(
        wallet::audit(&serde_json::to_vec(&value).unwrap(), AuditPin::default()),
        Err(AppError::Invalid)
    );
}
#[test]
fn portable_audit_events_have_exact_interoperable_hashes_without_an_open_event_namespace() {
    for event in [
        "key.portable_create",
        "key.portable_rotate",
        "key.portable_rewrap",
        "key.portable_migrate",
        "key.portable_read",
        "key.rewrapped",
    ] {
        let mut value = fixtures()["auditResponse"].clone();
        let item = value["data"]["items"][0].as_object_mut().unwrap();
        item.insert("event".into(), json!(event));
        item.remove("hash");
        let hash = gen_cloud::hex(&gen_crypto::digest(&serde_json::to_vec(&item).unwrap()));
        item.insert("hash".into(), json!(hash));
        assert!(
            wallet::audit(&serde_json::to_vec(&value).unwrap(), AuditPin::default()).is_ok(),
            "{event}"
        );
        value["data"]["items"][0]["event"] = json!("key.portable_arbitrary_grant");
        assert_eq!(
            wallet::audit(&serde_json::to_vec(&value).unwrap(), AuditPin::default()),
            Err(AppError::Unsupported)
        );
    }
}
#[test]
fn wallet_mutations_never_accept_plain_key_bytes_or_old_commit_revisions() {
    assert!(
        wallet::put(
            [1; 32],
            0,
            [2; 32],
            Algorithm::MlDsa65,
            [3; 32],
            [4; 32],
            b"plaintext private key"
        )
        .is_err()
    );
    let bytes = serde_json::to_vec(&fixtures()["createdResponse"]).unwrap();
    assert_eq!(wallet::mutation_revision(&bytes, 0), Ok(1));
    assert_eq!(
        wallet::mutation_revision(&bytes, 1),
        Err(AppError::StaleInstance)
    );
    assert!(wallet::revoke([0; 32], 0, [2; 32]).is_err());
    let mut response = fixtures()["listResponse"].clone();
    response["error"] = json!("unauthorized");
    assert!(wallet::page(&serde_json::to_vec(&response).unwrap(), 0).is_err());
}
#[test]
fn readable_audit_and_versions_are_bounded_and_bind_the_requested_key_and_cursor() {
    use gen_app_contract::key_portfolio::AuditEvent;
    let fixture = fixtures();
    let bytes = serde_json::to_vec(&fixture["auditResponse"]).unwrap();
    let page = wallet::history::page(&bytes, AuditPin::default()).unwrap();
    assert_eq!(page.items[0].unwrap().event, AuditEvent::Created);
    assert_eq!(
        page.verified_to,
        wallet::audit(&bytes, AuditPin::default()).unwrap()
    );
    let key = fixture["listResponse"]["data"]["items"][0].clone();
    let id = [17; 32];
    let mut key = key;
    key["keyId"] = json!(gen_cloud::hex(&id));
    let value = json!({"items":[key.clone()],"next":null});
    let p = wallet::history::versions(&serde_json::to_vec(&value).unwrap(), id, 0).unwrap();
    assert_eq!(p.items[0].as_ref().unwrap().version, 1);
    assert!(wallet::history::versions(&serde_json::to_vec(&value).unwrap(), [18; 32], 0).is_err());
    assert!(wallet::history::versions(&serde_json::to_vec(&value).unwrap(), id, 1).is_err());
    let oversized = json!({"items":vec![key;9],"next":null});
    assert!(matches!(
        wallet::history::versions(&serde_json::to_vec(&oversized).unwrap(), id, 0),
        Err(AppError::Capacity)
    ));
    assert!(wallet::history::path(0, 0).is_err());
}
#[test]
fn recovery_coverage_and_revocation_do_not_confuse_a_local_kit_with_server_protection() {
    let value = json!({"available":true,"epoch":1,"kitDigest":gen_cloud::hex(&[1;32]),"ownerAnchor":gen_cloud::hex(&[2;32]),"active":true,"coveredKeys":1,"activeKeys":3,"requiredKeys":1,"pendingEpoch":0,"pendingDigest":gen_cloud::hex(&[0;32]),"pendingCoveredKeys":0});
    let page = gen_cloud::recovery::status(&serde_json::to_vec(&value).unwrap()).unwrap();
    assert_eq!(page.covered_keys, 1);
    assert_eq!(page.active_keys, 3);
    assert!(page.local.is_none());
    let mut invalid = value.clone();
    invalid["coveredKeys"] = json!(4);
    assert!(gen_cloud::recovery::status(&serde_json::to_vec(&invalid).unwrap()).is_err());
    invalid = value;
    invalid["active"] = json!(false);
    assert!(gen_cloud::recovery::status(&serde_json::to_vec(&invalid).unwrap()).is_err());
    let revoked = json!({"epoch":1,"kitDigest":gen_cloud::hex(&[1;32]),"active":false});
    assert!(
        gen_cloud::recovery::revoked(&serde_json::to_vec(&revoked).unwrap(), 1, [1; 32]).is_ok()
    );
    assert!(
        gen_cloud::recovery::revoked(&serde_json::to_vec(&revoked).unwrap(), 2, [1; 32]).is_err()
    );
    assert!(core::mem::size_of::<gen_app_contract::key_portfolio::Projection>() < 2304);
}
#[test]
fn descending_history_verifies_the_same_forward_chain_with_eight_records_per_page() {
    use gen_cloud::{hex, wallet::history};
    let mut pin = AuditPin::default();
    let mut records = Vec::new();
    for sequence in 1..=257u64 {
        let mut row = json!({"sequence":sequence,"event":"key.created","operationId":hex(&[1;32]),"actor":hex(&[2;32]),"at":1000+sequence,"revision":sequence,"binding":hex(&[3;32]),"keyId":hex(&[4;32]),"previousHash":hex(&pin.hash)});
        let hash = gen_crypto::digest(&serde_json::to_vec(&row).unwrap());
        row["hash"] = json!(hex(&hash));
        records.push(row);
        pin = AuditPin {
            sequence,
            revision: sequence,
            hash,
        };
    }
    let mut forward = AuditPin::default();
    let mut forward_work = 0;
    for chunk in records.chunks(32) {
        forward = wallet::audit(
            &serde_json::to_vec(&json!({"items":chunk,"next":null})).unwrap(),
            forward,
        )
        .unwrap();
        forward_work += chunk.len();
    }
    assert_eq!(forward, pin);
    let selected: Vec<_> = records.iter().rev().take(8).cloned().collect();
    let value = json!({"items":selected,"next":249});
    let bytes = serde_json::to_vec(&value).unwrap();
    let (page, cursor) = history::backward_page(&bytes, pin).unwrap();
    assert_eq!(page.items.iter().flatten().count(), 8);
    assert_eq!(cursor.sequence, 249);
    assert_eq!(cursor.hash, id_from_json(&records[248]["hash"]));
    assert_eq!(page.items[0].unwrap().sequence, 257);
    assert_eq!(page.items[7].unwrap().sequence, 250);
    assert_eq!(page.verified_to, pin);
    assert_eq!(page.next, Some(249));
    assert_eq!(forward_work, 257);
    assert_eq!(value["items"].as_array().unwrap().len(), 8);
    for field in ["actor", "binding", "previousHash", "operationId", "hash"] {
        let mut bad = value.clone();
        bad["items"][0][field] = json!(hex(&[9; 32]));
        assert!(
            history::backward_page(&serde_json::to_vec(&bad).unwrap(), pin).is_err(),
            "{field}"
        );
    }
    let mut truncated = value.clone();
    truncated["items"].as_array_mut().unwrap().remove(0);
    assert!(history::backward_page(&serde_json::to_vec(&truncated).unwrap(), pin).is_err());
    let mut cursor_forged = value;
    cursor_forged["next"] = json!(248);
    assert!(history::backward_page(&serde_json::to_vec(&cursor_forged).unwrap(), pin).is_err());
    assert!(history::backward_page(&bytes, cursor).is_err());
    fn id_from_json(value: &Value) -> [u8; 32] {
        let s = value.as_str().unwrap();
        let mut out = [0; 32];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap();
        }
        out
    }
}
