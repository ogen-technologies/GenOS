use gen_telephony::{Error, esim::es9};

// SGP.22 ASN.1 fields and RFC4648 bytes generated independently with Python's
// base64/json; this is a framing vector, not a forged certificate acceptance.
const INITIAL:&[u8]=br#"{"header":{"functionExecutionStatus":{"status":"Executed-Success"}},"transactionId":"01","serverSigned1":"MC6AAQGBEGFiY2RlZmdoaWprbG1ub3CDBXNtZHAxhBBBQkNERUZHSElKS0xNTk9Q","serverSignature1":"XzdAAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQ==","euiccCiPKIdToBeUsed":"BBQCAgICAgICAgICAgICAgICAgICAg==","serverCertificate":"MAEA"}"#;

#[test]
fn independent_es9_initial_response_is_bound_to_challenge_host_transaction() {
    let mut scratch = [0; 4096];
    let v = es9::initial(INITIAL, &mut scratch).unwrap();
    assert_eq!(&v.transaction[..v.transaction_len], &[1]);
    assert!(
        v.server
            .validate(&[1], b"abcdefghijklmnop", "smdp1")
            .is_ok()
    );
    assert_eq!(
        v.server.validate(&[2], b"abcdefghijklmnop", "smdp1"),
        Err(Error::Stale)
    );
    assert_eq!(
        v.server.validate(&[1], b"abcdefghijklmnop", "smdp2"),
        Err(Error::Stale)
    );
}
#[test]
fn json_duplicates_truncation_escapes_status_extensions_and_bad_base64_fail() {
    let mut scratch = [0; 4096];
    for n in 0..INITIAL.len() {
        assert!(es9::initial(&INITIAL[..n], &mut scratch).is_err());
    }
    let input = core::str::from_utf8(INITIAL).unwrap();
    for bad in [
        input.replace(
            "\"transactionId\":\"01\"",
            "\"transactionId\":\"01\",\"transactionId\":\"02\"",
        ),
        input.replace("Executed-Success", "Failed"),
        input.replace("\"01\"", "\"0Z\""),
        input.replace("MAEA", "M==="),
        input.replace("\"transactionId\"", "\"transaction\\u0049d\""),
        input.replace("\"transactionId\"", "\"extension\":\"x\",\"transactionId\""),
    ] {
        assert!(es9::initial(bad.as_bytes(), &mut scratch).is_err());
    }
}
#[test]
fn metadata_requires_explicit_policy_support() {
    let base = [
        0xbf, 0x25, 18, 0x5a, 10, 0x98, 0x10, 0x32, 0x54, 0x76, 0x98, 0x10, 0x32, 0x54, 0xf6, 0x91,
        1, b'A', 0x92, 1, b'B',
    ];
    es9::validate_metadata(&base).unwrap();
    let mut restricted = base.to_vec();
    restricted[2] += 4;
    restricted.extend_from_slice(&[0x99, 2, 4, 0x40]);
    assert_eq!(es9::validate_metadata(&restricted), Err(Error::Unsupported));
}
#[test]
fn initiate_request_has_standard_json_and_actual_card_info() {
    let mut info = vec![0xbf, 0x20, 53, 0x82, 3, 2, 2, 2, 0xa9, 22, 4, 20];
    info.extend_from_slice(&[1; 20]);
    info.extend_from_slice(&[0xaa, 22, 4, 20]);
    info.extend_from_slice(&[2; 20]);
    let mut out = [0; 512];
    let n = es9::initiate(&[0; 16], &info, "smdp.example", &mut out).unwrap();
    let json = core::str::from_utf8(&out[..n]).unwrap();
    assert!(json.starts_with("{\"euiccChallenge\":\"AAAAAAAAAAAAAAAAAAAAAA==\",\"euiccInfo1\":"));
    assert!(json.ends_with("\"smdpAddress\":\"smdp.example\"}"));
    info[5] = 3;
    assert_eq!(
        es9::initiate(&[0; 16], &info, "smdp.example", &mut out),
        Err(Error::Unsupported)
    );
}
