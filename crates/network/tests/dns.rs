use gen_network::dns::{self, Data, Error, Kind, Name, Query, Section};

fn query(kind: Kind) -> Query {
    Query {
        name: Name::parse("_sip._udp.Example.org.").unwrap(),
        kind,
    }
}
fn response(query: Query, count: u16) -> Vec<u8> {
    let mut b = vec![0; dns::MAX_QUERY];
    let len = query.encode(0x1234, &mut b).unwrap();
    b.truncate(len);
    b[2] = 0x81;
    b[3] = 0x80;
    b[6..8].copy_from_slice(&count.to_be_bytes());
    b
}
fn rr(b: &mut Vec<u8>, kind: u16, payload: &[u8]) {
    b.extend_from_slice(&[0xc0, 12]);
    b.extend_from_slice(&kind.to_be_bytes());
    b.extend_from_slice(&[0, 1, 0, 0, 0, 60]);
    b.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    b.extend_from_slice(payload);
}
#[test]
fn name_encoding_correlation_and_address_records() {
    assert_eq!(
        Name::parse("EXample.org.").unwrap(),
        Name::parse("example.org").unwrap()
    );
    for bad in ["", "a..b", "é.org", "a b.org", ".org"] {
        assert_eq!(Name::parse(bad), Err(Error::Name));
    }
    assert!(Name::parse(&format!("{}.org", "a".repeat(64))).is_err());
    let q = query(Kind::Aaaa);
    let mut b = response(q, 2);
    rr(&mut b, 1, &[192, 0, 2, 1]);
    rr(
        &mut b,
        28,
        &[0x20, 1, 0xdb, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
    );
    let mut records = [None; 4];
    assert_eq!(dns::decode(&b, 0x1234, &q, &mut records), Ok(2));
    assert_eq!(records[0].unwrap().data, Data::A([192, 0, 2, 1]));
    assert_eq!(records[1].unwrap().section, Section::Answer);
    assert_eq!(records[1].unwrap().ttl, 60);
    assert_eq!(
        dns::decode(&b, 0x1235, &q, &mut records),
        Err(Error::Mismatch)
    );
    assert!(records.iter().all(Option::is_none));
    assert_eq!(
        dns::decode(&b, 0x1234, &query(Kind::A), &mut records),
        Err(Error::Mismatch)
    );
}
#[test]
fn srv_naptr_cname_and_section_ownership_are_retained() {
    let q = query(Kind::Naptr);
    let mut b = response(q, 3);
    b[10..12].copy_from_slice(&1u16.to_be_bytes());
    let mut srv = vec![0, 10, 0, 20, 0x13, 0xc4];
    srv.extend_from_slice(Name::parse("proxy.example.org").unwrap().wire());
    rr(&mut b, 33, &srv);
    let mut naptr = vec![0, 10, 0, 20, 1, b's', 7];
    naptr.extend_from_slice(b"SIP+D2U");
    naptr.push(0);
    naptr.extend_from_slice(q.name.wire());
    rr(&mut b, 35, &naptr);
    rr(&mut b, 5, &[0xc0, 12]);
    rr(&mut b, 1, &[192, 0, 2, 3]);
    let mut out = [None; 4];
    assert_eq!(dns::decode(&b, 0x1234, &q, &mut out), Ok(4));
    assert!(matches!(
        out[0].unwrap().data,
        Data::Srv {
            priority: 10,
            weight: 20,
            port: 5060,
            ..
        }
    ));
    assert!(matches!(
        out[1].unwrap().data,
        Data::Naptr {
            order: 10,
            preference: 20,
            flags: "s",
            service: "SIP+D2U",
            regexp: "",
            ..
        }
    ));
    assert_eq!(out[2].unwrap().data, Data::Cname(q.name));
    assert_eq!(out[3].unwrap().section, Section::Additional);
}
#[test]
fn malformed_tail_never_publishes_partial_answers() {
    let q = query(Kind::A);
    let mut b = response(q, 2);
    rr(&mut b, 1, &[192, 0, 2, 1]);
    rr(&mut b, 1, &[1, 2, 3]);
    let mut out = [None; 2];
    assert_eq!(dns::decode(&b, 0x1234, &q, &mut out), Err(Error::Malformed));
    assert!(out.iter().all(Option::is_none));
    let mut b = response(q, 2);
    rr(&mut b, 1, &[1, 2, 3, 4]);
    rr(&mut b, 1, &[5, 6, 7, 8]);
    assert_eq!(
        dns::decode(&b, 0x1234, &q, &mut out[..1]),
        Err(Error::Capacity)
    );
    assert!(out.iter().all(Option::is_none));
}
#[test]
fn compression_cycles_forward_pointers_and_srv_compression_fail_closed() {
    let q = query(Kind::Srv);
    let mut b = response(q, 1);
    let at = b.len();
    b.extend_from_slice(&[0xc0, (at as u8)]);
    b.extend_from_slice(&[0; 12]);
    let mut out = [None; 2];
    assert_eq!(dns::decode(&b, 0x1234, &q, &mut out), Err(Error::Malformed));
    let mut b = response(q, 1);
    rr(&mut b, 33, &[0, 1, 0, 1, 0x13, 0xc4, 0xc0, 12]);
    assert_eq!(dns::decode(&b, 0x1234, &q, &mut out), Err(Error::Malformed));
    // A backward pointer can cycle through an earlier label; hop cap catches it.
    let mut b = response(q, 1);
    let at = b.len();
    b.extend_from_slice(&[1, b'a', 0xc0, at as u8]);
    b.extend_from_slice(&[0; 12]);
    assert_eq!(dns::decode(&b, 0x1234, &q, &mut out), Err(Error::Malformed));
}
#[test]
fn truncation_rcode_and_resource_limits_are_explicit() {
    let q = query(Kind::A);
    let mut b = response(q, 0);
    let mut out = [None; 2];
    b[2] |= 2;
    assert_eq!(dns::decode(&b, 0x1234, &q, &mut out), Err(Error::Truncated));
    b[2] &= !2;
    b[3] |= 3;
    let mut out = [None; 2];
    assert_eq!(
        dns::decode(&b, 0x1234, &q, &mut out),
        Err(Error::Response(3))
    );
    b[3] = 0x80;
    b[7] = 65;
    let mut out = [None; 2];
    assert_eq!(dns::decode(&b, 0x1234, &q, &mut out), Err(Error::Capacity));
    b[7] = 0;
    b.push(0);
    let mut out = [None; 2];
    assert_eq!(dns::decode(&b, 0x1234, &q, &mut out), Err(Error::Malformed));
    for len in 0..12 {
        assert!(dns::decode(&b[..len], 0x1234, &q, &mut out).is_err());
    }
}
#[test]
fn every_truncated_valid_record_is_rejected_without_panicking() {
    let q = query(Kind::Naptr);
    let mut b = response(q, 1);
    let mut n = vec![0, 10, 0, 20, 1, b's', 7];
    n.extend_from_slice(b"SIP+D2U");
    n.push(0);
    n.extend_from_slice(q.name.wire());
    rr(&mut b, 35, &n);
    let mut out = [None; 2];
    assert_eq!(dns::decode(&b, 0x1234, &q, &mut out), Ok(1));
    for len in 0..b.len() {
        assert!(
            dns::decode(&b[..len], 0x1234, &q, &mut out).is_err(),
            "length={len}"
        );
        assert!(out.iter().all(Option::is_none));
    }
}
