use base64ct::{Base64, Encoding};
use gen_app_contract::{AppError, key_portfolio::AuditPin};
use gen_cloud::{
    hex,
    lifecycle::{DeviceProposal, EnrollmentTrust, RecoveryTrust},
};
use gen_crypto::{CLOUD_DEVICE_CONTEXT, LocalVault, RECOVERY_PROOF_CONTEXT, Vault, digest};
use serde_json::json;
const ORIGIN: &str = "https://cloud.ogen.test";
#[test]
fn device_pages_enforce_order_capacity_epoch_and_truthful_identity_strength() {
    let item = |n: u8| json!({"deviceId":hex(&[n;32]),"label":"Appareil","epoch":1,"active":true,"current":false,"identityStrength":"device-key"});
    let reply = serde_json::to_vec(
        &json!({"code":200,"data":{"items":[item(1),item(2)],"next":hex(&[2;32])}}),
    )
    .unwrap();
    let page = gen_cloud::lifecycle::devices_page(&reply).unwrap();
    assert_eq!(page.next, Some([2; 32]));
    let mut attested = item(1);
    attested["identityStrength"] = json!("hardware-attested");
    for value in [
        json!({"items":[item(1),item(1)],"next":null}),
        json!({"items":[item(1)],"next":hex(&[2;32])}),
        json!({"items":[attested],"next":null}),
    ] {
        assert!(gen_cloud::lifecycle::devices_page(&serde_json::to_vec(&value).unwrap()).is_err());
    }
}
#[test]
fn enrollment_and_recovery_bind_public_key_digests_origin_account_and_both_private_credentials() {
    let (mut owner, _, _) =
        LocalVault::create(&mut b"lifecycle owner test secret".to_vec()).unwrap();
    let signing = owner.create_cloud_signing_key().unwrap();
    let public = owner.cloud_signing_public(&signing).unwrap();
    let (secret, kit) = owner
        .create_recovery_kit([7; 32], ORIGIN, 1, AuditPin::default(), &signing)
        .unwrap();
    let (mut target, _, _) =
        LocalVault::create(&mut b"lifecycle target test secret".to_vec()).unwrap();
    let target_signing = target.create_cloud_signing_key().unwrap();
    let target_public = target.cloud_signing_public(&target_signing).unwrap();
    let receiving = target.create_cloud_receiver().unwrap();
    let proposal = DeviceProposal::new(
        target_public.clone(),
        receiving.public.clone(),
        "Nouvel appareil",
        [3; 32],
    )
    .unwrap();
    let mut transcript = json!({"schema":"ogen.device.enrollment.v2","audience":ORIGIN,"accountId":hex(&[7;32]),"approvingDeviceId":hex(&digest(&public)),"operationId":hex(&[3;32]),"challengeId":hex(&[4;32]),"nonce":hex(&[5;32]),"expiresAt":1120,"deviceId":hex(&proposal.device),"publicKeyDigest":hex(&proposal.device),"receivingPublicDigest":hex(&digest(&receiving.public)),"receivingKeyVersion":1,"label":"Nouvel appareil"});
    let message = [
        b"OGEN-CLOUD-DEVICE-2\n".as_slice(),
        serde_json::to_vec(&transcript).unwrap().as_slice(),
    ]
    .concat();
    let response = json!({"challengeId":hex(&[4;32]),"expiresAt":1120,"message":Base64::encode_string(&message)});
    let challenge = proposal
        .enrollment_challenge(
            &serde_json::to_vec(&response).unwrap(),
            EnrollmentTrust {
                audience: ORIGIN,
                account: [7; 32],
                approver: digest(&public),
                now: 1000,
                epoch: 3,
            },
        )
        .unwrap();
    let mut target_signature = target
        .sign_cloud_device_approval(&target_signing, challenge.message(1001, 3).unwrap())
        .unwrap();
    let mut approval = owner
        .sign_cloud_device_approval(&signing, challenge.message(1001, 3).unwrap())
        .unwrap();
    assert!(
        Vault::verify(
            &target_public,
            &message,
            CLOUD_DEVICE_CONTEXT,
            &target_signature
        )
        .unwrap()
    );
    challenge
        .completion(&mut target_signature, &mut approval, 1001, 3)
        .unwrap();
    assert!(target_signature.iter().all(|b| *b == 0) && approval.iter().all(|b| *b == 0));
    assert_eq!(challenge.message(1120, 3), Err(AppError::StaleInstance));
    transcript
        .as_object_mut()
        .unwrap()
        .remove("approvingDeviceId");
    transcript["schema"] = json!("ogen.account.recovery.v2");
    transcript["recoveryEpoch"] = json!(1);
    transcript["kitDigest"] = json!(hex(&kit.digest().unwrap()));
    let message = [
        format!("OGEN-CLOUD-RECOVERY-2\n{ORIGIN}\n").as_bytes(),
        serde_json::to_vec(&transcript).unwrap().as_slice(),
    ]
    .concat();
    let response=serde_json::to_vec(&json!({"challengeId":hex(&[4;32]),"expiresAt":1120,"message":Base64::encode_string(&message),"kit":Base64::encode_string(&kit.encode().unwrap())})).unwrap();
    let challenge = proposal
        .recovery_challenge(
            &response,
            RecoveryTrust {
                audience: ORIGIN,
                account: [7; 32],
                owner_anchor: digest(&public),
                kit_digest: kit.digest().unwrap(),
                now: 1000,
                epoch: 3,
            },
        )
        .unwrap();
    let mut new_signature = target
        .sign_cloud_device_approval(&target_signing, challenge.message(1001, 3).unwrap())
        .unwrap();
    let body = challenge
        .completion(&secret, &mut new_signature, 1001, 3)
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(
        Vault::verify(
            &kit.authentication_public,
            &message,
            RECOVERY_PROOF_CONTEXT,
            &Base64::decode_vec(value["recoverySignature"].as_str().unwrap()).unwrap()
        )
        .unwrap()
    );
    assert!(new_signature.iter().all(|b| *b == 0));
    assert!(
        proposal
            .recovery_challenge(
                &response,
                RecoveryTrust {
                    audience: ORIGIN,
                    account: [7; 32],
                    owner_anchor: digest(&public),
                    kit_digest: [9; 32],
                    now: 1000,
                    epoch: 3
                }
            )
            .is_err()
    );
    assert!(
        !body
            .windows(72)
            .any(|bytes| bytes == secret.display_code().as_ref())
    );
}
