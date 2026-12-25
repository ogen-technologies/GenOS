mod support;
use gen_ims::{
    Error,
    auth::{self, Algorithm},
    digest::Authenticator,
};
use gen_telephony::uicc;
use support::*;

// Expected digests independently generated with Python hashlib/OpenSSL and hmac,
// not with the implementation under test. Binary RES is a0..a7, CK=00..0f,
// IK=10..1f. The request body is "v=0\r\n"; response entity is empty.
#[test]
fn independent_digest_and_rspauth_vectors_for_all_supported_algorithms_and_qops() {
    for (algorithm, qop, response, rspauth) in [
        (
            "AKAv1-MD5",
            "auth",
            "f47699cb8bb90de57dc64d239cdb49c3",
            "d5067c5da683ae821c8b57a1eb309293",
        ),
        (
            "AKAv1-MD5",
            "auth-int",
            "51929aaa497b7e8f08d0920f03638bf2",
            "2db985c4ab8524742e9a5f60aee738db",
        ),
        (
            "AKAv2-MD5",
            "auth",
            "8c5ce5ba8535f089e70b75d59b902dc3",
            "1cf0c2911b7637ceb1308640bfb39857",
        ),
        (
            "AKAv2-MD5",
            "auth-int",
            "cdfcb2253ba24442f9ad02a47bfb82f2",
            "7f46b2c7ad92e35aca8bf0bd6311bc64",
        ),
        (
            "AKAv2-SHA-256",
            "auth",
            "ac507880f919f82d693308cd52ad4ff8ac6102776054d57d3cc07b90d57762ab",
            "122b40cd6323743e290ae8f4235deca24d2882a964abbb153cf24327ef981d18",
        ),
        (
            "AKAv2-SHA-256",
            "auth-int",
            "74dce1abd9bcf85db6691a1f5da46515eddbac04178fa5d18f6edb2b63d471af",
            "11cb5f426c06afb0072e9b3072bf529deb0238719eb96f52a1770160dfb8d1f7",
        ),
    ] {
        let (authorization, _) = authorization(algorithm, qop);
        assert!(
            authorization
                .header()
                .contains(&format!("response=\"{response}\"")),
            "{algorithm} {qop}"
        );
        assert!(authorization.header().contains("nc=00000001"));
        let proof = authorization
            .verify(5, 3, &info(rspauth, qop), b"")
            .unwrap();
        assert_eq!(proof.generation(), 5);
        assert_eq!(proof.exchange(), 1);
    }
}
#[test]
fn session_key_masking_is_exact_and_not_truncated() {
    for (algorithm, ck, ik) in [
        (
            "AKAv2-MD5",
            "ce1e7f4c22a8adc26b50bcfb8a7dca33",
            "df2ecde13c2796ac7fc58abe17287c6e",
        ),
        (
            "AKAv2-SHA-256",
            "66f20f76c8c1a1fec582aea57f6772cdafd1f44f31d4ce4f7fb969534e9c7c9d",
            "02a9de687858226f59b54318cd4fdda8215b9c3c81819002dd9ec87495d7fa0f",
        ),
    ] {
        let (mut auth, _) = authorization(algorithm, "auth");
        let keys = auth.take_session_keys().unwrap();
        assert_eq!(keys.cipher(), unhex(ck));
        assert_eq!(keys.integrity(), unhex(ik));
        assert!(auth.take_session_keys().is_none());
    }
}
#[test]
fn forged_rspauth_context_and_body_never_create_mutual_proof() {
    let good = info("2db985c4ab8524742e9a5f60aee738db", "auth-int");
    for forged in [
        good.replace("2db985", "3db985"),
        good.replace(CNONCE, "ffffffffffffffffffffffffffffffff"),
        good.replace("00000001", "00000002"),
        good.replace("auth-int", "auth"),
        format!("{good},nc=00000001"),
    ] {
        let (auth, _) = authorization("AKAv1-MD5", "auth-int");
        assert!(auth.verify(5, 3, &forged, b"").is_err());
    }
    let (auth, _) = authorization("AKAv1-MD5", "auth-int");
    assert_eq!(
        auth.verify(5, 3, &good, b"changed").err(),
        Some(Error::Authentication)
    );
    let (auth, _) = authorization("AKAv1-MD5", "auth-int");
    assert_eq!(auth.verify(6, 3, &good, b"").err(), Some(Error::Stale));
    let (auth, _) = authorization("AKAv1-MD5", "auth-int");
    assert_eq!(
        auth.verify(5, 30_000, &good, b"").err(),
        Some(Error::Expired)
    );
    let (auth, _) = authorization("AKAv1-MD5", "auth-int");
    assert_eq!(
        auth.verify(5, 0, &good, b"").err(),
        Some(Error::ClockRollback)
    );
}
#[test]
fn auts_resynchronization_never_provides_keys_or_authentication() {
    let input = challenge("AKAv2-SHA-256", "auth");
    let ch = auth::parse(&input).unwrap();
    let mut owner = Authenticator::new(5).unwrap();
    let pending = owner.begin(5, 0, 100, &ch, CNONCE).unwrap();
    let ticket = pending.ticket();
    let mut bytes = vec![0xdc, 14];
    bytes.extend(0..14);
    bytes.extend([0x90, 0]);
    let result = uicc::decode_aka(&bytes).unwrap();
    let mut auth = owner
        .complete(pending, ticket, 5, 1, Ok(result), request())
        .unwrap();
    assert!(auth.is_resynchronization());
    assert!(auth.take_session_keys().is_none());
    assert!(auth.header().contains("auts=\"AAECAwQFBgcICQoLDA0=\""));
    assert_eq!(
        auth.verify(5, 2, "", b"").err(),
        Some(Error::Authentication)
    );
}
#[test]
fn challenge_replay_and_uicc_ticket_lifetime_are_enforced() {
    let input = challenge("AKAv1-MD5", "auth");
    let ch = auth::parse(&input).unwrap();
    let mut owner = Authenticator::new(5).unwrap();
    let pending = owner.begin(5, 0, 100, &ch, CNONCE).unwrap();
    let ticket = pending.ticket();
    assert_eq!(
        owner
            .complete(pending, ticket, 5, 100, Ok(sim_success()), request())
            .err(),
        Some(Error::Expired)
    );
    assert_eq!(
        owner.begin(5, 100, 200, &ch, CNONCE).err(),
        Some(Error::Replay)
    );
    let mut owner = Authenticator::new(6).unwrap();
    let pending = owner.begin(6, 0, 100, &ch, CNONCE).unwrap();
    let issued = pending.ticket();
    assert_eq!(
        owner
            .complete(pending, ticket, 6, 1, Ok(sim_success()), request())
            .err(),
        Some(Error::Stale)
    );
    assert_ne!(issued, ticket);
    // The failed reply consumed its pending request; a fresh challenge can
    // proceed without a separate cancel, but the old RAND remains rejected.
    let next_input = input.replace(NONCE, &NONCE.replacen("AA", "AQ", 1));
    let next = auth::parse(&next_input).unwrap();
    assert!(owner.begin(6, 2, 100, &next, CNONCE).is_ok());
    let mut owner = Authenticator::new(5).unwrap();
    let pending = owner.begin(5, 0, 100, &ch, CNONCE).unwrap();
    let ticket = pending.ticket();
    assert_eq!(
        owner
            .complete(
                pending,
                ticket,
                5,
                1,
                Err(gen_telephony::Error::Rejected),
                request()
            )
            .err(),
        Some(Error::Authentication)
    );
}
#[test]
fn strongest_challenge_is_selected_and_no_plain_digest_downgrade() {
    let v1 = challenge("AKAv1-MD5", "auth");
    let v2 = challenge("AKAv2-SHA-256", "auth-int");
    assert_eq!(
        auth::select([v1.as_str(), v2.as_str()], Algorithm::AkaV1Md5)
            .unwrap()
            .algorithm,
        Algorithm::AkaV2Sha256
    );
    assert_eq!(
        auth::select([v1.as_str()], Algorithm::AkaV2Sha256).err(),
        Some(Error::Unsupported)
    );
    assert_eq!(
        auth::select(
            [v1.replace("AKAv1-MD5", "MD5").as_str()],
            Algorithm::AkaV1Md5
        )
        .err(),
        Some(Error::Unsupported)
    );
}
