mod support;
use core::net::{IpAddr, Ipv4Addr};
use gen_ims::{
    Error,
    security::{Access, Agreement, Parameters, Ports, Protection, Role, ServerList},
    sip::{Encoder, Message, Method},
};
use support::*;
const SERVER: &str = "tls;q=0.9, ipsec-3gpp;alg=null;ealg=aes-gcm-us;spi-c=2049;spi-s=2050;port-c=50000;port-s=50001;q=0.8";
fn local() -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1))
}
fn peer() -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2))
}
fn parameters() -> Parameters {
    Parameters {
        spi_client: 1025,
        spi_server: 1026,
        ports: Ports {
            client: 40000,
            server: 40001,
        },
    }
}
fn access() -> Access {
    let (mut auth, ticket) = authorization("AKAv1-MD5", "auth");
    let mut agreement = Agreement::new(parameters(), 5, 0, 60_000).unwrap();
    agreement.observe_server(5, 2, ticket, SERVER).unwrap();
    agreement
        .install(5, 3, auth.take_session_keys().unwrap(), local(), peer())
        .unwrap()
}
fn udp(src: u16, dst: u16, data: &[u8]) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend(src.to_be_bytes());
    p.extend(dst.to_be_bytes());
    p.extend(((data.len() + 8) as u16).to_be_bytes());
    p.extend([0, 0]);
    p.extend(data);
    p
}

#[test]
fn strict_server_selection_preserves_all_alternatives_for_verify() {
    let list = ServerList::parse(SERVER).unwrap();
    assert_eq!(list.offers().count(), 2);
    assert_eq!(list.select().unwrap().protection, Protection::AesGcmUs);
    assert_eq!(list.select().unwrap().preference, 800);
    let (_, ticket) = authorization("AKAv1-MD5", "auth");
    let mut agreement = Agreement::new(parameters(), 5, 0, 60_000).unwrap();
    agreement.observe_server(5, 2, ticket, SERVER).unwrap();
    let mut buffer = [0; 4096];
    let mut encoded = Encoder::request(&mut buffer, Method::Register, "sip:ims.example").unwrap();
    agreement.protected_headers(&mut encoded).unwrap();
    let n = encoded.finish(b"").unwrap();
    let parsed = Message::datagram(&buffer[..n]).unwrap();
    assert_eq!(parsed.header("Security-Verify"), Ok(Some(SERVER)));
    assert_eq!(
        parsed.header("Security-Client"),
        Ok(Some(agreement.client()))
    );
    assert_eq!(parsed.header("Require"), Ok(Some("sec-agree")));
    assert_eq!(parsed.header("Proxy-Require"), Ok(Some("sec-agree")));
}
#[test]
fn ambiguity_downgrade_and_spi_collision_are_rejected() {
    for input in [
        SERVER.replace("q=0.8", "q=0.9"),
        SERVER.replace("q=0.8", "q=0.8;Q=0.7"),
        SERVER.replace("q=0.8", "q=1.001"),
        SERVER.replace("port-c=50000", "port-c=65536"),
        SERVER.replace("spi-c=2049", "spi-c=2050"),
        SERVER.replace("port-c=50000", "port-c=50001"),
        SERVER.replace("spi-c=2049", "spi-c=1"),
        format!("{SERVER},"),
    ] {
        assert!(ServerList::parse(&input).is_err());
    }
    for input in [
        SERVER.replace("aes-gcm-us", "aes-gcm"),
        SERVER.replace("aes-gcm-us", "null"),
        SERVER.replace(";spi-c=2049", ";prot=ah;spi-c=2049"),
        SERVER.replace(";spi-c=2049", ";mod=tun;spi-c=2049"),
        SERVER.replace("q=0.8", "q=0"),
    ] {
        assert_eq!(
            ServerList::parse(&input).unwrap().select().err(),
            Some(Error::Unsupported)
        );
    }
    let (_, ticket) = authorization("AKAv1-MD5", "auth");
    let mut agreement = Agreement::new(parameters(), 5, 0, 60_000).unwrap();
    assert_eq!(
        agreement.observe_server(5, 2, ticket, &SERVER.replace("spi-c=2049", "spi-c=1025")),
        Err(Error::Syntax)
    );
}
#[test]
fn four_esp_directions_match_independent_kdf_and_aesgcm_vectors() {
    // Python hmac-SHA256 KDF(000102..1f, 59||AES_GCM_SALT||000c)
    // gives salt 99ca2318. cryptography/OpenSSL produced these ESP fixtures.
    let mut access = access();
    let mut wire = [0; 256];
    for (role, src, dst, expected) in [
        (
            Role::Client,
            40000,
            50001,
            "00000802000000010000000000000001dcb1539b96e4abfdc721865077fcca48a05ff5106420972071aa2630eabc671b",
        ),
        (
            Role::Server,
            40001,
            50000,
            "000008010000000100000000000000016c03ffb108becdee5df81442c905930db610412d769a3dc97b10a71400d61d04",
        ),
    ] {
        let n = access
            .seal(role, 5, 4, 17, &udp(src, dst, b"PING"), &mut wire)
            .unwrap();
        assert_eq!(&wire[..n], unhex(expected));
    }
    for (index, (role, expected, src, dst)) in [
        (
            Role::Client,
            "00000401000000010000000000000001c99f8715921b23b9f90ab8f2e69700283eb2cce3c4f4481a2596422cddcdce43",
            50001,
            40000,
        ),
        (
            Role::Server,
            "00000402000000010000000000000001b3a038c2244f4190a103dfb647c0cc3bbbaae22af9807baca9d6bdc97600082c",
            50000,
            40001,
        ),
    ].into_iter().enumerate() {
        let mut scratch = [0; 256];
        let result = access
            .open(5, 5 + 2 * index as u64, peer(), local(), &unhex(expected), &mut scratch)
            .unwrap();
        assert_eq!(result.role, role);
        assert_eq!(result.protocol, 17);
        assert_eq!(result.payload, udp(src, dst, b"PONG"));
        assert_eq!(
            access
                .open(5, 6 + 2 * index as u64, peer(), local(), &unhex(expected), &mut scratch)
                .err(),
            Some(Error::Authentication)
        );
    }
}
#[test]
fn authenticated_wrong_selector_is_erased_and_revoke_is_terminal() {
    let mut access = access();
    let wrong = unhex(
        "00000401000000010000000000000001c99c8715921b23b9f90ab8f2e6970028f1a9e73a9f80c92fb4af40b813f5dda2",
    );
    let mut scratch = [0; 256];
    assert_eq!(
        access
            .open(5, 4, peer(), local(), &wrong, &mut scratch)
            .err(),
        Some(Error::Authentication)
    );
    assert!(scratch.iter().all(|b| *b == 0));
    assert_eq!(
        access.seal(
            Role::Client,
            5,
            5,
            17,
            &udp(40001, 50001, b"PING"),
            &mut scratch
        ),
        Err(Error::Authentication)
    );
    access.revoke();
    assert_eq!(
        access.seal(
            Role::Client,
            5,
            6,
            17,
            &udp(40000, 50001, b"PING"),
            &mut scratch
        ),
        Err(Error::Stale)
    );
    assert_eq!(
        access.seal(
            Role::Client,
            0,
            6,
            17,
            &udp(40000, 50001, b"PING"),
            &mut scratch
        ),
        Err(Error::Stale)
    );
}
#[test]
fn unsupported_key_mapping_and_expired_uicc_material_cannot_install() {
    let (mut auth, ticket) = authorization("AKAv2-SHA-256", "auth");
    let mut agreement = Agreement::new(parameters(), 5, 0, 60_000).unwrap();
    agreement.observe_server(5, 2, ticket, SERVER).unwrap();
    assert_eq!(
        agreement
            .install(5, 3, auth.take_session_keys().unwrap(), local(), peer())
            .err(),
        Some(Error::Unsupported)
    );
    let (mut auth, ticket) = authorization("AKAv1-MD5", "auth");
    let mut agreement = Agreement::new(parameters(), 5, 0, 60_000).unwrap();
    agreement.observe_server(5, 2, ticket, SERVER).unwrap();
    assert_eq!(
        agreement
            .install(
                5,
                30_000,
                auth.take_session_keys().unwrap(),
                local(),
                peer()
            )
            .err(),
        Some(Error::Expired)
    );
}
#[test]
fn truncated_and_flooded_security_headers_are_bounded() {
    for end in 0..SERVER.len() {
        let _ = ServerList::parse(&SERVER[..end]);
    }
    let flood = (1..=9)
        .map(|i| format!("tls;q=0.{i}"))
        .collect::<Vec<_>>()
        .join(",");
    assert_eq!(ServerList::parse(&flood).err(), Some(Error::Capacity));
}

#[test]
fn rollback_across_directions_revokes_every_association() {
    let mut access = access();
    let mut buffer = [0; 256];
    access
        .seal(
            Role::Client,
            5,
            50,
            17,
            &udp(40000, 50001, b"PING"),
            &mut buffer,
        )
        .unwrap();
    assert_eq!(
        access.seal(
            Role::Server,
            5,
            49,
            17,
            &udp(40001, 50000, b"PING"),
            &mut buffer
        ),
        Err(Error::ClockRollback)
    );
    assert_eq!(
        access.seal(
            Role::Client,
            5,
            51,
            17,
            &udp(40000, 50001, b"PING"),
            &mut buffer
        ),
        Err(Error::Stale)
    );
}
