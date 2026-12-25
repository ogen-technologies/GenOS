use mqtt_protocol_core::mqtt::{
    common::{ArcPayload, IntoPayload},
    packet::{MqttBinary, MqttString},
};
use zeroize::Zeroize;
#[test]
fn owned_authentication_buffers_use_the_same_volatile_erasure_as_drop() {
    let mut username = MqttString::new("private-user").unwrap();
    let mut password = MqttBinary::new(b"private-password").unwrap();
    assert!(username.as_bytes().ends_with(b"private-user"));
    assert!(password.as_bytes().ends_with(b"private-password"));
    username.zeroize();
    password.zeroize();
    assert!(username.as_bytes().iter().all(|b| *b == 0));
    assert!(password.as_bytes().iter().all(|b| *b == 0));
    drop(username);
    drop(password);
}
#[test]
fn shared_payload_is_preserved_until_its_final_owner_then_erased() {
    let first = vec![0x51; 128].into_payload();
    let mut last = first.clone();
    drop(first);
    assert_eq!(last.as_slice(), &[0x51; 128]);
    last.zeroize();
    assert!(last.as_slice().iter().all(|b| *b == 0));
}
#[test]
fn owned_vec_and_string_paths_preserve_wire_bytes_then_erase() {
    let mut bytes = vec![0xa5; 96].into_payload();
    assert_eq!(bytes.as_slice(), &[0xa5; 96]);
    bytes.zeroize();
    assert!(bytes.as_slice().iter().all(|b| *b == 0));
    let mut text = String::from("a private value").into_payload();
    assert_eq!(text.as_slice(), b"a private value");
    text.zeroize();
    assert!(text.as_slice().iter().all(|b| *b == 0));
    let mut empty = ArcPayload::default();
    empty.zeroize();
}
