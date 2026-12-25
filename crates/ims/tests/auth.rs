use gen_ims::{
    Error,
    auth::{self, Algorithm},
};

// Independently encoded octets 00..1f, followed by ASCII "server".
const NONCE: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh9zZXJ2ZXI=";
fn challenge(nonce: &str) -> String {
    format!(
        "Digest realm=\"ims.example\", nonce=\"{nonce}\", algorithm=AKAv1-MD5, qop=\"auth,auth-int\", opaque=\"server-state\", stale=false"
    )
}

#[test]
fn aka_challenge_preserves_wire_nonce_and_extracts_exact_sim_inputs() {
    let input = challenge(NONCE);
    let parsed = auth::parse(&input).unwrap();
    assert_eq!(parsed.realm, "ims.example");
    assert_eq!(parsed.nonce, NONCE);
    assert_eq!(parsed.opaque, Some("server-state"));
    assert_eq!(parsed.algorithm, Algorithm::AkaV1Md5);
    assert!(parsed.auth && parsed.auth_int && !parsed.stale);
    let sim_input = parsed.decode_nonce().unwrap();
    assert_eq!(
        sim_input.rand(),
        &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]
    );
    assert_eq!(
        sim_input.autn(),
        &[
            16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31
        ]
    );
    assert_eq!(sim_input.server_data(), b"server");
}

#[test]
fn ambiguous_downgraded_and_injected_authentication_fails_closed() {
    let input = challenge(NONCE);
    for changed in [
        format!("{input}, Realm=\"different\""),
        format!("{input}, nonce=\"second\""),
        input.replace("auth,auth-int", "auth,auth"),
        format!("{input}, vendor=one, VENDOR=two"),
    ] {
        assert_eq!(auth::parse(&changed).err(), Some(Error::Duplicate));
    }
    for changed in [
        input.replace("AKAv1-MD5", "MD5"),
        input.replace("AKAv1-MD5", "SHA-256"),
        input.replace(", algorithm=AKAv1-MD5", ""),
        input.replace(", qop=\"auth,auth-int\"", ""),
        input.replace("ims.example", "ims\\.example"),
    ] {
        assert_eq!(auth::parse(&changed).err(), Some(Error::Unsupported));
    }
    for changed in [
        format!("{input},"),
        input.replace("ims.example", "ims\r\nInjected: yes"),
        input.replace("stale=false", "stale=maybe"),
    ] {
        assert_eq!(auth::parse(&changed).err(), Some(Error::Syntax));
    }
}

#[test]
fn malformed_or_short_aka_nonce_never_reaches_sim() {
    for nonce in [
        "AAAA",
        "!invalid!",
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==",
        "AAAA====",
    ] {
        let input = challenge(nonce);
        let parsed = auth::parse(&input).unwrap();
        assert!(parsed.decode_nonce().is_err());
    }
    assert_eq!(
        auth::parse(&challenge(&"A".repeat(348))).err(),
        Some(Error::Syntax)
    );
    let input = challenge(NONCE).replace("AKAv1-MD5", "AKAv2-MD5");
    assert_eq!(auth::parse(&input).unwrap().algorithm, Algorithm::AkaV2Md5);
}

#[test]
fn challenge_work_is_bounded_on_truncation_and_parameter_flood() {
    let input = challenge(NONCE);
    for end in 0..input.len() {
        let _ = auth::parse(&input[..end]);
    }
    let mut flood = input;
    for i in 0..24 {
        flood.push_str(&format!(", x{i}=1"));
    }
    assert_eq!(auth::parse(&flood).err(), Some(Error::Capacity));
    assert_eq!(
        auth::parse(&" ".repeat(auth::MAX_CHALLENGE_BYTES + 1)).err(),
        Some(Error::Capacity)
    );
}
