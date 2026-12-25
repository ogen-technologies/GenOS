use gen_ims::{
    Error,
    dialog::{Dialog, Incoming, State},
    sip::{Message, Method, StartLine},
    transaction::Key,
};
const INVITE:&[u8]=b"INVITE sip:bob@example.net SIP/2.0\r\nVia: SIP/2.0/UDP 192.0.2.1:5060;branch=z9hG4bK-invite\r\nFrom: Alice <sip:alice@example.org>;tag=a1\r\nTo: Bob <sip:bob@example.net>\r\nCall-ID: call-1\r\nCSeq: 10 INVITE\r\nContact: <sip:alice@192.0.2.1:5060>\r\nContent-Length: 0\r\n\r\n";
fn success(routes: &str) -> Vec<u8> {
    format!("SIP/2.0 200 OK\r\nVia: SIP/2.0/UDP 192.0.2.1:5060;branch=z9hG4bK-invite\r\nFrom: Alice <sip:alice@example.org>;tag=a1\r\nTo: Bob <sip:bob@example.net>;tag=b2\r\nCall-ID: call-1\r\nCSeq: 10 INVITE\r\nContact: <sip:bob@192.0.2.2:5070>\r\n{routes}Content-Length: 0\r\n\r\n").into_bytes()
}
fn client(routes: &str) -> Dialog {
    Dialog::from_success(
        8,
        100,
        &Message::datagram(INVITE).unwrap(),
        &Message::datagram(&success(routes)).unwrap(),
        &Key::new("z9hG4bK-invite", "call-1", 10, Method::Invite).unwrap(),
    )
    .unwrap()
}
const VIA: &str = "SIP/2.0/UDP 192.0.2.1:5060;branch=z9hG4bK-new";
#[test]
fn uac_reverses_route_set_and_ack_retains_invite_sequence() {
    let mut d = client("Record-Route: <sip:edge.example;lr>, <sip:core.example;lr>\r\n");
    assert_eq!(
        d.route_set().collect::<Vec<_>>(),
        ["sip:core.example;lr", "sip:edge.example;lr"]
    );
    let mut out = [0; 4096];
    for _ in 0..2 {
        let n = d
            .encode(8, 101, Method::Ack, VIA, None, b"", &mut out)
            .unwrap();
        let m = Message::datagram(&out[..n]).unwrap();
        assert_eq!(m.cseq().unwrap(), (10, Method::Ack));
        assert!(matches!(
            m.start,
            StartLine::Request {
                uri: "sip:bob@192.0.2.2:5070",
                ..
            }
        ));
    }
    let n = d
        .encode(8, 102, Method::Bye, VIA, None, b"", &mut out)
        .unwrap();
    assert_eq!(
        Message::datagram(&out[..n]).unwrap().cseq().unwrap(),
        (11, Method::Bye)
    );
    assert_eq!(d.state(), State::Terminating);
    assert_eq!(
        d.encode(8, 103, Method::Bye, VIA, None, b"", &mut out),
        Err(Error::Stale)
    );
}
#[test]
fn strict_router_moves_first_hop_into_request_uri_and_appends_remote_target() {
    let mut d = client("Record-Route: <sip:edge.example;lr>, <sip:strict.example>\r\n");
    let mut out = [0; 4096];
    let n = d
        .encode(8, 100, Method::Ack, VIA, None, b"", &mut out)
        .unwrap();
    let m = Message::datagram(&out[..n]).unwrap();
    assert!(matches!(
        m.start,
        StartLine::Request {
            uri: "sip:strict.example",
            ..
        }
    ));
    assert_eq!(
        m.headers()
            .filter(|h| h.name == "Route")
            .map(|h| h.value)
            .collect::<Vec<_>>(),
        ["<sip:edge.example;lr>", "<sip:bob@192.0.2.2:5070>"]
    );
}
fn inbound(method: &str, cseq: u32, tag: &str) -> Vec<u8> {
    format!("{method} sip:alice@192.0.2.1 SIP/2.0\r\nVia: SIP/2.0/UDP peer;branch=z9hG4bK-peer\r\nFrom: Bob <sip:bob@example.net>;tag={tag}\r\nTo: Alice <sip:alice@example.org>;tag=a1\r\nCall-ID: call-1\r\nCSeq: {cseq} {method}\r\nContent-Length: 0\r\n\r\n").into_bytes()
}
#[test]
fn remote_cseq_and_tags_reject_replays_without_repeating_call_actions() {
    let mut d = client("");
    let b = inbound("INFO", 33, "b2");
    let m = Message::datagram(&b).unwrap();
    assert_eq!(d.incoming(8, 100, &m), Ok(Incoming::New(Method::Info)));
    assert_eq!(d.incoming(8, 101, &m), Ok(Incoming::Duplicate));
    for b in [
        inbound("BYE", 32, "b2"),
        inbound("BYE", 33, "b2"),
        inbound("BYE", 34, "attacker"),
    ] {
        assert_eq!(
            d.incoming(8, 102, &Message::datagram(&b).unwrap()),
            Err(Error::Stale)
        );
    }
    let b = inbound("BYE", 34, "b2");
    let m = Message::datagram(&b).unwrap();
    assert_eq!(d.incoming(8, 103, &m), Ok(Incoming::RemoteBye));
    assert_eq!(d.incoming(8, 104, &m), Ok(Incoming::Duplicate));
    d.terminate();
    assert!(d.remote_target().is_empty());
    assert_eq!(d.incoming(8, 105, &m), Err(Error::Stale));
}
#[test]
fn server_ack_and_route_order_are_independent_of_client_role() {
    let input = String::from_utf8(INVITE.to_vec()).unwrap().replace(
        "Content-Length:",
        "Record-Route: <sip:first;lr>, <sip:second;lr>\r\nContent-Length:",
    );
    let mut d = Dialog::accept_invite(
        8,
        0,
        &Message::datagram(input.as_bytes()).unwrap(),
        "b2",
        "<sip:bob@192.0.2.2>",
        99,
    )
    .unwrap();
    assert_eq!(d.state(), State::AwaitingAck);
    assert_eq!(
        d.route_set().collect::<Vec<_>>(),
        ["sip:first;lr", "sip:second;lr"]
    );
    let ack = String::from_utf8(INVITE.to_vec())
        .unwrap()
        .replace("INVITE ", "ACK ")
        .replace("10 INVITE", "10 ACK")
        .replace(
            "To: Bob <sip:bob@example.net>",
            "To: Bob <sip:bob@example.net>;tag=b2",
        );
    assert_eq!(
        d.incoming(8, 1, &Message::datagram(ack.as_bytes()).unwrap()),
        Ok(Incoming::Ack)
    );
    assert_eq!(d.state(), State::Confirmed);
    assert_eq!(
        d.incoming(8, 2, &Message::datagram(ack.as_bytes()).unwrap()),
        Ok(Incoming::Duplicate)
    );
}
#[test]
fn malformed_or_unmatched_success_cannot_create_dialog() {
    let key = Key::new("z9hG4bK-invite", "call-1", 10, Method::Invite).unwrap();
    for bytes in [
        success("").replace_bytes(b"tag=b2", b"tag=b2;tag=evil"),
        success("Record-Route: <sip:a;lr>,\r\n"),
        success("").replace_bytes(b"call-1", b"other-1"),
    ] {
        assert!(
            Dialog::from_success(
                8,
                0,
                &Message::datagram(INVITE).unwrap(),
                &Message::datagram(&bytes).unwrap(),
                &key
            )
            .is_err()
        );
    }
    let mut d = client("");
    let mut out = [0; 4096];
    assert_eq!(
        d.encode(8, 99, Method::Bye, VIA, None, b"", &mut out),
        Err(Error::ClockRollback)
    );
    assert!(d.remote_target().is_empty());
}
trait ReplaceBytes {
    fn replace_bytes(self, from: &[u8], to: &[u8]) -> Vec<u8>;
}
impl ReplaceBytes for Vec<u8> {
    fn replace_bytes(self, from: &[u8], to: &[u8]) -> Vec<u8> {
        String::from_utf8(self)
            .unwrap()
            .replace(
                core::str::from_utf8(from).unwrap(),
                core::str::from_utf8(to).unwrap(),
            )
            .into_bytes()
    }
}

#[test]
fn reinvite_target_refresh_preserves_routes_and_ack_uses_its_new_sequence() {
    let mut d = client("Record-Route: <sip:proxy;lr>\r\n");
    let mut out = [0; 4096];
    let sdp=b"v=0\r\no=- 1 2 IN IP4 192.0.2.1\r\ns=-\r\nc=IN IP4 192.0.2.1\r\nt=0 0\r\nm=audio 5000 RTP/AVP 0\r\na=sendonly\r\n";
    let n = d
        .encode(
            8,
            101,
            Method::Invite,
            VIA,
            Some("application/sdp"),
            sdp,
            &mut out,
        )
        .unwrap();
    let offer = Message::datagram(&out[..n]).unwrap();
    assert_eq!(offer.cseq().unwrap(), (11, Method::Invite));
    assert_eq!(
        offer.header("Contact").unwrap(),
        Some("<sip:alice@192.0.2.1:5060>")
    );
    assert_eq!(offer.body, sdp);
    assert_eq!(
        d.encode(
            8,
            102,
            Method::Invite,
            VIA,
            Some("application/sdp"),
            sdp,
            &mut out
        ),
        Err(Error::Capacity)
    );
    assert!(out.iter().all(|b| *b == 0));
    let response = String::from_utf8(success("Record-Route: <sip:evil-rewrite;lr>\r\n"))
        .unwrap()
        .replace("10 INVITE", "11 INVITE")
        .replace("z9hG4bK-invite", "z9hG4bK-new")
        .replace("192.0.2.2:5070", "192.0.2.3:5080");
    let key = Key::new("z9hG4bK-new", "call-1", 11, Method::Invite).unwrap();
    d.refresh_target(
        8,
        103,
        &Message::datagram(response.as_bytes()).unwrap(),
        &key,
    )
    .unwrap();
    assert_eq!(d.route_set().collect::<Vec<_>>(), ["sip:proxy;lr"]);
    assert_eq!(d.remote_target(), "sip:bob@192.0.2.3:5080");
    let n = d
        .encode(8, 104, Method::Ack, VIA, None, b"", &mut out)
        .unwrap();
    assert_eq!(
        Message::datagram(&out[..n]).unwrap().cseq().unwrap(),
        (11, Method::Ack)
    );
    assert_eq!(
        d.refresh_target(
            8,
            105,
            &Message::datagram(response.as_bytes()).unwrap(),
            &key
        ),
        Err(Error::Stale)
    );
}
#[test]
fn originally_outbound_dialog_accepts_remote_reinvite_and_its_ack() {
    let mut d = client("");
    let invite = String::from_utf8(inbound("INVITE", 77, "b2"))
        .unwrap()
        .replace(
            "Content-Length:",
            "Contact: <sip:bob@192.0.2.9>\r\nContent-Length:",
        );
    let m = Message::datagram(invite.as_bytes()).unwrap();
    assert_eq!(d.incoming(8, 101, &m), Ok(Incoming::New(Method::Invite)));
    assert_eq!(d.remote_target(), "sip:bob@192.0.2.2:5070");
    d.accept_remote_refresh(8, 102, &m).unwrap();
    assert_eq!(d.remote_target(), "sip:bob@192.0.2.9");
    let ack = inbound("ACK", 77, "b2");
    assert_eq!(
        d.incoming(8, 103, &Message::datagram(&ack).unwrap()),
        Ok(Incoming::Ack)
    );
    assert_eq!(
        d.incoming(8, 104, &Message::datagram(&ack).unwrap()),
        Ok(Incoming::Duplicate)
    );
}
