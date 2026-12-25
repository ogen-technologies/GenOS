use base64ct::{Base64, Encoding};
use gen_app_contract::AppError;
use gen_cloud::{Login, Purpose, hex};
use serde_json::json;
const ORIGIN: &str = "https://cloud.ogen.test";
fn login() -> Login {
    Login::new(
        Purpose::Register,
        "Owner@ogen-technologies.com",
        vec![7; 1952],
        [3; 32],
        8,
    )
    .unwrap()
}
fn challenge(login: &Login, expires: u64) -> serde_json::Value {
    let id = hex(&[4; 32]);
    let nonce = hex(&[5; 32]);
    let message = format!(
        "OGEN-CLOUD-AUTH-1\n{ORIGIN}\nregister\nowner@ogen-technologies.com\n{}\n{}\n{}\n{id}\n{nonce}\n{expires}",
        hex(&login.device()),
        hex(&login.device()),
        hex(&[3; 32])
    );
    json!({"challengeId":id,"nonce":nonce,"expiresAt":expires,"audience":ORIGIN,"message":Base64::encode_string(message.as_bytes())})
}
#[test]
fn exact_framing_binds_purpose_device_account_operation_audience_and_expiry() {
    let login = login();
    let value = challenge(&login, 1120);
    let wire = serde_json::to_vec(&value).unwrap();
    let challenge = login.challenge(&wire, ORIGIN, 1000, 8).unwrap();
    assert!(
        challenge
            .message(1001, 8)
            .unwrap()
            .starts_with(b"OGEN-CLOUD-AUTH-1\nhttps://")
    );
    let mut signature = vec![6; 3309];
    let body = challenge.completion(&mut signature, 1001, 8).unwrap();
    assert!(signature.iter().all(|b| *b == 0));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()["signature"],
        Base64::encode_string(&[6; 3309])
    );
    for (audience, now, epoch) in [
        ("https://evil.test", 1000, 8),
        (ORIGIN, 1120, 8),
        (ORIGIN, 1000, 9),
    ] {
        assert!(login.challenge(&wire, audience, now, epoch).is_err());
    }
    let mut changed = value;
    changed["nonce"] = json!(hex(&[6; 32]));
    assert!(matches!(
        login.challenge(&serde_json::to_vec(&changed).unwrap(), ORIGIN, 1000, 8),
        Err(AppError::Authentication)
    ));
}
#[test]
fn response_limits_and_opaque_sessions_do_not_survive_epoch_or_deadline() {
    let login = login();
    assert!(matches!(
        login.challenge(&vec![b' '; 16385], ORIGIN, 1000, 8),
        Err(AppError::Capacity)
    ));
    let value = json!({"data":{"accountId":hex(&[1;32]),"deviceId":hex(&login.device()),"sessionToken":hex(&[2;32]),"expiresAt":1900},"success":true});
    let bytes = serde_json::to_vec(&value).unwrap();
    let session = login.session(&bytes, 1000, 8).unwrap();
    assert_eq!(session.bearer(1000, 8).unwrap().as_str(), hex(&[2; 32]));
    assert_eq!(session.bearer(1900, 8), Err(AppError::StaleInstance));
    assert_eq!(session.bearer(1000, 9), Err(AppError::StaleInstance));
    let mut value = value;
    value["success"] = json!(false);
    assert!(matches!(
        login.session(&serde_json::to_vec(&value).unwrap(), 1000, 8),
        Err(AppError::Denied)
    ));
}
#[test]
fn malformed_or_different_devices_cannot_be_bound_as_the_local_profile() {
    assert!(
        Login::new(
            Purpose::Register,
            "owner@evil.test",
            vec![0; 1952],
            [1; 32],
            1
        )
        .is_err()
    );
    assert!(
        Login::new(
            Purpose::Login,
            "owner@ogen-technologies.com",
            vec![0; 1951],
            [1; 32],
            1
        )
        .is_err()
    );
    let login = login();
    let bytes=serde_json::to_vec(&json!({"accountId":hex(&[1;32]),"deviceId":hex(&[9;32]),"sessionToken":hex(&[2;32]),"expiresAt":1001})).unwrap();
    assert!(matches!(
        login.session(&bytes, 1000, 8),
        Err(AppError::Authentication)
    ));
}
