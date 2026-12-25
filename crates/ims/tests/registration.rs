mod support;
use core::net::{IpAddr, Ipv4Addr};
use gen_ims::{
    Error, auth,
    digest::{Authenticator, Authorization, Request as DigestRequest},
    registration::{self, Event, Owner},
    security::{Access, AccessSet, Agreement, Parameters, Ports},
    sip::{Message, Method, Transport},
    transaction::Key,
};
use gen_telephony::uicc;
use support::*;
// rspauth values independently generated with Python hashlib, not this crate.
const PROOFS: [&str; 2] = [
    "d5067c5da683ae821c8b57a1eb309293",
    "39ab1541f31ad2cf26c9d5bcbad86f5c",
];
fn credentials(owner: &mut Authenticator, index: usize, same_key: bool) -> (Authorization, Access) {
    let nonce = if index == 0 {
        NONCE
    } else {
        "AQECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8="
    };
    let wire =
        format!("Digest realm=\"ims.example\",nonce=\"{nonce}\",algorithm=AKAv1-MD5,qop=\"auth\"");
    let c = auth::parse(&wire).unwrap();
    let pending = owner
        .begin(5, 1 + index as u64 * 2, 30_000, &c, CNONCE)
        .unwrap();
    let ticket = pending.ticket();
    let mut sim = vec![0xdb, 8];
    sim.extend(0xa0..0xa8);
    sim.push(16);
    let offset = if same_key { 0 } else { (index * 32) as u8 };
    sim.extend(offset..offset + 16);
    sim.push(16);
    sim.extend(offset + 16..offset + 32);
    sim.extend([0x90, 0]);
    let mut authorization = owner
        .complete(
            pending,
            ticket,
            5,
            2 + index as u64 * 2,
            Ok(uicc::decode_aka(&sim).unwrap()),
            DigestRequest {
                body: b"",
                ..request()
            },
        )
        .unwrap();
    let shift = index as u32 * 100;
    let mut agreement = Agreement::new(
        Parameters {
            spi_client: 1025 + shift,
            spi_server: 1026 + shift,
            ports: Ports {
                client: 40000 + index as u16 * 2,
                server: 40001 + index as u16 * 2,
            },
        },
        5,
        0,
        120_000,
    )
    .unwrap();
    agreement
        .observe_server(
            5,
            2,
            ticket,
            &format!(
                "ipsec-3gpp;alg=null;ealg=aes-gcm-us;spi-c={};spi-s={};port-c={};port-s={}",
                2049 + shift,
                2050 + shift,
                50000 + index * 2,
                50001 + index * 2
            ),
        )
        .unwrap();
    let access = agreement
        .install(
            5,
            3,
            authorization.take_session_keys().unwrap(),
            IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)),
            IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2)),
        )
        .unwrap();
    (authorization, access)
}
fn key(cseq: u32) -> Key {
    Key::new("z9hG4bK-register", "registration", cseq, Method::Register).unwrap()
}
fn response(cseq: u32, index: usize, contact: &str) -> Vec<u8> {
    format!("SIP/2.0 200 OK\r\nVia: SIP/2.0/UDP 192.0.2.1;branch=z9hG4bK-register\r\nCall-ID: registration\r\nCSeq: {cseq} REGISTER\r\nContact: {contact}\r\nService-Route: <sip:proxy.ims.example;lr>\r\nAuthentication-Info: {}\r\nContent-Length: 0\r\n\r\n",info(PROOFS[index],"auth")).into_bytes()
}
fn contact() -> &'static str {
    "<sip:alice@192.0.2.1:40000>"
}
#[test]
fn protected_wire_and_mutual_response_commit_registration_then_refresh_only_once() {
    let mut authenticator = Authenticator::new(5).unwrap();
    let (mut authorization, access) = credentials(&mut authenticator, 0, false);
    assert!(authorization.take_session_keys().is_none());
    let mut out = [0; 4096];
    let n = registration::encode(
        &registration::Request {
            registrar: "sip:ims.example",
            via: "SIP/2.0/UDP 192.0.2.1;branch=z9hG4bK-register",
            from: "<sip:alice@ims.example>;tag=local",
            to: "<sip:alice@ims.example>",
            call_id: "registration",
            cseq: 1,
            contact: contact(),
            expires_seconds: 60,
        },
        &authorization,
        &access,
        &mut out,
    )
    .unwrap();
    let wire = Message::datagram(&out[..n]).unwrap();
    assert_eq!(
        wire.header("Authorization").unwrap(),
        Some(authorization.header())
    );
    assert!(wire.header("Security-Verify").unwrap().is_some());
    let mut registration = Owner::new(5, 0).unwrap();
    registration
        .sent(
            5,
            4,
            access,
            authorization,
            key(1),
            contact(),
            60,
            Transport::Datagram,
        )
        .unwrap();
    assert_eq!(registration.expires_at(), None);
    assert_eq!(registration.poll(5, 504), Ok(Event::Retransmit));
    let bytes = response(1, 0, "<sip:alice@192.0.2.1:40000>;expires=60");
    assert_eq!(
        registration.response(5, 600, &Message::datagram(&bytes).unwrap()),
        Ok(Event::Registered { expires_ms: 60_600 })
    );
    assert_eq!(
        registration.service_routes().collect::<Vec<_>>(),
        ["sip:proxy.ims.example;lr"]
    );
    assert_eq!(registration.poll(5, 48_600), Ok(Event::RefreshRequired));
    assert_eq!(registration.poll(5, 48_601), Ok(Event::None));
    assert_eq!(registration.poll(5, 60_600), Ok(Event::Expired));
    assert_eq!(registration.expires_at(), None);
    assert!(registration.service_routes().next().is_none());
}
#[test]
fn forged_rspauth_wrong_contact_and_ambiguous_expiry_cannot_publish() {
    for replacement in ["wrong-proof", "wrong-contact", "duplicate-expiry"] {
        let mut authenticator = Authenticator::new(5).unwrap();
        let (auth, access) = credentials(&mut authenticator, 0, false);
        let mut owner = Owner::new(5, 0).unwrap();
        owner
            .sent(5, 4, access, auth, key(1), contact(), 60, Transport::Stream)
            .unwrap();
        let valid =
            String::from_utf8(response(1, 0, "<sip:alice@192.0.2.1:40000>;expires=60")).unwrap();
        let bytes = match replacement {
            "wrong-proof" => valid.replace(PROOFS[0], "00000000000000000000000000000000"),
            "wrong-contact" => valid.replace("alice@192.0.2.1", "other@192.0.2.1"),
            _ => valid.replace("expires=60", "expires=60;expires=120"),
        };
        assert!(
            owner
                .response(5, 5, &Message::datagram(bytes.as_bytes()).unwrap())
                .is_err()
        );
        assert_eq!(owner.expires_at(), None);
        assert!(owner.access().active_ticket().is_none());
        assert!(owner.access().pending_mut(5, 6).is_err());
    }
}
#[test]
fn rollover_requires_new_keys_exact_proof_and_bounded_old_receive_window() {
    let mut authenticator = Authenticator::new(5).unwrap();
    let (a, access) = credentials(&mut authenticator, 0, false);
    let mut sets = AccessSet::new(5, 0).unwrap();
    let first = sets.stage(access, 4).unwrap();
    assert!(sets.active_ticket().is_none());
    sets.activate(
        a.verify(5, 5, &info(PROOFS[0], "auth"), b"").unwrap(),
        5,
        32_000,
    )
    .unwrap();
    assert_eq!(sets.active_ticket(), Some(first));
    let (a, access) = credentials(&mut authenticator, 1, false);
    let second = sets.stage(access, 6).unwrap();
    assert_eq!(sets.active_ticket(), Some(first));
    sets.activate(
        a.verify(5, 7, &info(PROOFS[1], "auth"), b"").unwrap(),
        7,
        100,
    )
    .unwrap();
    assert_eq!(sets.active_ticket(), Some(second));
    assert_eq!(sets.deadline(), Some(107));
    sets.poll(5, 107).unwrap();
    assert_eq!(sets.deadline(), Some(120_000));
    assert_eq!(sets.poll(5, 106), Err(Error::ClockRollback));
    assert!(sets.active_ticket().is_none());
    assert_eq!(sets.poll(5, 108), Err(Error::Stale));
}
#[test]
fn rekey_cannot_reuse_aead_key_salt_even_with_fresh_spis() {
    let mut authenticator = Authenticator::new(5).unwrap();
    let (a, access) = credentials(&mut authenticator, 0, false);
    let mut sets = AccessSet::new(5, 0).unwrap();
    sets.stage(access, 4).unwrap();
    sets.activate(a.verify(5, 5, &info(PROOFS[0], "auth"), b"").unwrap(), 5, 0)
        .unwrap();
    let (_, access) = credentials(&mut authenticator, 1, true);
    assert_eq!(sets.stage(access, 6), Err(Error::Replay));
    assert!(sets.active_ticket().is_some());
}
#[test]
fn refresh_failure_does_not_extend_original_binding_or_retry_automatically() {
    let mut authenticator = Authenticator::new(5).unwrap();
    let (a, access) = credentials(&mut authenticator, 0, false);
    let mut r = Owner::new(5, 0).unwrap();
    r.sent(5, 4, access, a, key(1), contact(), 60, Transport::Stream)
        .unwrap();
    r.response(
        5,
        5,
        &Message::datagram(&response(1, 0, "<sip:alice@192.0.2.1:40000>;expires=60")).unwrap(),
    )
    .unwrap();
    let (a, access) = credentials(&mut authenticator, 1, false);
    r.sent(5, 6, access, a, key(2), contact(), 60, Transport::Stream)
        .unwrap();
    let failed = String::from_utf8(response(2, 1, "<sip:alice@192.0.2.1:40000>;expires=60"))
        .unwrap()
        .replace("200 OK", "403 Forbidden");
    assert_eq!(
        r.response(5, 7, &Message::datagram(failed.as_bytes()).unwrap()),
        Ok(Event::Rejected(403))
    );
    assert_eq!(r.expires_at(), Some(60_005));
    assert_eq!(r.poll(5, 60_005), Ok(Event::Expired));
}

#[test]
fn owner_storage_is_fixed_and_does_not_require_a_body_sized_allocation() {
    let access = core::mem::size_of::<AccessSet>();
    let registration = core::mem::size_of::<Owner>();
    let dialog = core::mem::size_of::<gen_ims::dialog::Dialog>();
    let server = core::mem::size_of::<gen_ims::server::Transaction>();
    eprintln!(
        "IMS owner bytes: access={access}, registration={registration}, dialog={dialog}, server={server}"
    );
    assert!(access <= 24 * 1024);
    assert!(registration <= 32 * 1024);
    assert!(dialog <= 6 * 1024);
    assert!(server <= 512);
}
