use gen_telephony::{
    Error, mms,
    sms::{self, binary},
};
fn pdu(header: &[u8], body: &[u8]) -> Vec<u8> {
    let mut raw = [0u8; 176];
    let n = sms::decode_hex(b"400A912143658709000462115121436500", &mut raw).unwrap();
    let mut p = raw[..n].to_vec();
    p.push((header.len() + 1 + body.len()) as u8);
    p.push(header.len() as u8);
    p.extend(header);
    p.extend(body);
    p
}
#[test]
fn binary_wap_port_and_concatenation_are_decoded_without_text_projection() {
    let raw = pdu(
        &[5, 4, 11, 132, 35, 240, 0, 3, 7, 2, 1],
        b"\x2a\x06\x03\xbe\xaf\x84",
    );
    let m = binary::decode_wap_deliver(&raw).unwrap();
    assert_eq!(m.origin.as_str(), "+1234567890");
    assert_eq!(m.destination_port, 2948);
    assert_eq!(m.source_port, 9200);
    assert_eq!(m.concatenation.unwrap().part, 1);
    assert_eq!(m.data(), b"\x2a\x06\x03\xbe\xaf\x84");
    assert_eq!(sms::decode_deliver(&raw).unwrap_err(), Error::Unsupported);
    assert!(!format!("{m:?}").contains("1234567890"));
}
#[test]
fn binary_wap_rejects_hostile_headers_dcs_ports_and_truncation() {
    let valid = pdu(&[5, 4, 11, 132, 35, 240], b"push");
    for n in 0..valid.len() {
        assert!(binary::decode_wap_deliver(&valid[..n]).is_err(), "{n}");
    }
    for h in [
        &[5, 4, 11, 133, 35, 240][..],
        &[5, 4, 11, 132, 0, 0],
        &[5, 4, 11, 132, 35, 240, 5, 4, 11, 132, 35, 240],
        &[5, 4, 11, 132, 35, 240, 0, 3, 7, 9, 1],
        &[5, 4, 11, 132, 35, 240, 0, 3, 7, 2, 0],
        &[5, 3, 11, 132, 35],
    ] {
        assert!(binary::decode_wap_deliver(&pdu(h, b"a")).is_err());
    }
    for dcs in [0u8, 8, 0x24, 0x64, 0xc4, 0xe4] {
        let mut v = valid.clone();
        v[9] = dcs;
        assert!(binary::decode_wap_deliver(&v).is_err(), "{dcs:x}");
    }
    let mut extra = valid.clone();
    extra.push(0);
    assert!(binary::decode_wap_deliver(&extra).is_err());
}
#[test]
fn wsp_push_preserves_validated_notification_and_rejects_wrong_routes() {
    let notification=b"\x8c\x82\x98T1\0\x8d\x93\x8a\x80\x8e\x01\x64\x88\x03\x81\x01\x3c\x83http://mmsc.example/id\0";
    let mut push = vec![42, 6, 3, 0xbe, 0xaf, 0x84];
    push.extend(notification);
    assert_eq!(mms::push_payload(&push).unwrap(), notification);
    assert_eq!(
        mms::decode_push(&push).unwrap().kind,
        mms::Kind::Notification
    );
    for index in [1, 3, 5] {
        let mut bad = push.clone();
        bad[index] ^= 1;
        assert!(mms::push_payload(&bad).is_err());
    }
    for n in 0..push.len() {
        assert!(mms::push_payload(&push[..n]).is_err());
    }
}
