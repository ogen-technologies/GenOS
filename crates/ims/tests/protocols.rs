use gen_ims::{
    Error, sdp,
    sip::{Encoder, Message, Method, StartLine, StreamDecoder, Transport},
    transaction::{
        Action, Cancel, ClientTransaction, Key, RegistrationLifetime, RegistrationPhase, State,
    },
};

const INVITE: &[u8] = b"INVITE sip:bob@example.net SIP/2.0\r\nVia: SIP/2.0/UDP pc.example.org;branch=z9hG4bK-a1\r\nMax-Forwards: 70\r\nTo: Bob <sip:bob@example.net>\r\nFrom: Alice <sip:alice@example.org>;tag=1928301774\r\nCall-ID: call-1@example.org\r\nCSeq: 314159 INVITE\r\nContact: <sip:alice@pc.example.org>\r\nContent-Length: 0\r\n\r\n";

fn response(code: u16, method: Method) -> Vec<u8> {
    format!("SIP/2.0 {code} Result\r\nv: SIP/2.0/UDP pc.example.org;branch=z9hG4bK-a1\r\ni: call-1@example.org\r\nCSeq: 314159 {}\r\nContent-Length: 0\r\n\r\n", method.as_str()).into_bytes()
}
fn transaction(method: Method, transport: Transport) -> ClientTransaction {
    ClientTransaction::sent(
        Key::new("z9hG4bK-a1", "call-1@example.org", 314159, method).unwrap(),
        7,
        transport,
        0,
    )
    .unwrap()
}

#[test]
fn sip_example_fields_and_compact_identity_are_preserved() {
    let message = Message::datagram(INVITE).unwrap();
    assert!(matches!(
        message.start,
        StartLine::Request {
            method: Method::Invite,
            uri: "sip:bob@example.net"
        }
    ));
    assert_eq!(message.cseq(), Ok((314159, Method::Invite)));
    assert_eq!(message.header("i"), Ok(Some("call-1@example.org")));
    assert!(message.body.is_empty());
    assert_eq!(message.headers().count(), 8);
}

#[test]
fn stream_accepts_each_fragment_boundary_and_pipeline() {
    let first = b"SIP/2.0 200 OK\r\nContent-Length: 7\r\n\r\na\r\n\r\nbc";
    for split in 0..=first.len() {
        let mut decoder = StreamDecoder::<1024>::new();
        decoder.push(&first[..split]).unwrap();
        if split < first.len() {
            assert!(decoder.message().unwrap().is_none());
        }
        decoder.push(&first[split..]).unwrap();
        decoder.push(INVITE).unwrap();
        assert_eq!(decoder.message().unwrap().unwrap().body, b"a\r\n\r\nbc");
        decoder.consume().unwrap();
        assert_eq!(
            decoder.message().unwrap().unwrap().cseq(),
            Ok((314159, Method::Invite))
        );
        decoder.consume().unwrap();
        assert!(decoder.message().unwrap().is_none());
    }
}

#[test]
fn framing_rejects_ambiguity_and_poisoned_stream_requires_reset() {
    for packet in [
        b"SIP/2.0 200 OK\r\nContent-Length: 0\r\nl: 0\r\n\r\n".as_slice(),
        b"SIP/2.0 200 OK\r\nContent-Length: 0\r\nContent-Length: 1\r\n\r\na".as_slice(),
    ] {
        assert_eq!(Message::datagram(packet).err(), Some(Error::Duplicate));
        let mut decoder = StreamDecoder::<1024>::new();
        assert_eq!(decoder.push(packet), Err(Error::Duplicate));
        assert_eq!(decoder.push(INVITE), Err(Error::Stale));
        decoder.reset();
        decoder.push(INVITE).unwrap();
        assert!(decoder.message().unwrap().is_some());
    }
}

#[test]
fn malformed_fields_lengths_lines_and_cseq_are_rejected() {
    for packet in [
        "SIP/2.0 200 OK\r\nContent-Length: +1\r\n\r\na",
        "SIP/2.0 200 OK\r\nContent-Length: 1,1\r\n\r\na",
        "SIP/2.0 200 OK\r\nBad(Name): abc\r\nContent-Length: 0\r\n\r\n",
        "SIP/2.0 200 OK\r\nBad\nName: abc\r\nContent-Length: 0\r\n\r\n",
    ] {
        assert!(Message::datagram(packet.as_bytes()).is_err());
    }
    assert_eq!(
        Message::datagram(b"SIP/2.0 200 OK\r\nContent-Length: 16385\r\n\r\n").err(),
        Some(Error::Capacity)
    );
    let message = Message::datagram(
        b"INVITE sip:b@example.net SIP/2.0\r\nCSeq: 1 BYE\r\nContent-Length: 0\r\n\r\n",
    )
    .unwrap();
    assert_eq!(message.cseq(), Err(Error::Syntax));
    let message = Message::datagram(
        b"SIP/2.0 200 OK\r\nCSeq: 2147483648 INVITE\r\nContent-Length: 0\r\n\r\n",
    )
    .unwrap();
    assert_eq!(message.cseq(), Err(Error::Syntax));
}

#[test]
fn datagram_lengths_and_stream_missing_length_fail_closed() {
    let packet = b"SIP/2.0 200 OK\r\nContent-Length: 0\r\n\r\nextra";
    assert_eq!(Message::datagram(packet).err(), Some(Error::Syntax));
    assert_eq!(
        Message::datagram(b"SIP/2.0 200 OK\r\nContent-Length: 1\r\n\r\n").err(),
        Some(Error::Incomplete)
    );
    let mut decoder = StreamDecoder::<256>::new();
    assert_eq!(
        decoder.push(b"SIP/2.0 200 OK\r\nVia: test\r\n\r\n"),
        Err(Error::Missing)
    );
    assert_eq!(
        Message::datagram(b"SIP/2.0 200 OK\r\n\r\nabc")
            .unwrap()
            .body,
        b"abc"
    );
}

#[test]
fn fixed_stream_capacity_is_terminal_not_silent_truncation() {
    let mut decoder = StreamDecoder::<32>::new();
    assert_eq!(decoder.push(INVITE), Err(Error::Capacity));
    assert_eq!(decoder.consume(), Err(Error::Stale));
}

#[test]
fn encoder_computes_framing_and_rejects_header_injection() {
    let mut bytes = [0; 512];
    let mut encoder = Encoder::request(&mut bytes, Method::Message, "sip:bob@example.net").unwrap();
    assert_eq!(encoder.header("l", "900"), Err(Error::Duplicate));
    assert_eq!(encoder.header("From", "x\r\nVia: evil"), Err(Error::Syntax));
    encoder
        .header("Content-Type", "application/vnd.3gpp.sms")
        .unwrap();
    encoder.header("CSeq", "1 MESSAGE").unwrap();
    let length = encoder.finish(&[0, 1, 255, 4]).unwrap();
    let message = Message::datagram(&bytes[..length]).unwrap();
    assert_eq!(message.body, &[0, 1, 255, 4]);
    assert_eq!(message.header("Content-Length"), Ok(Some("4")));
    assert_eq!(
        Encoder::request(&mut bytes, Method::Invite, "sip:a\r\nx").err(),
        Some(Error::Syntax)
    );
}

#[test]
fn udp_invite_retransmits_and_stops_on_provisional() {
    let mut tx = transaction(Method::Invite, Transport::Datagram);
    assert_eq!(tx.deadline(), Some(500));
    assert_eq!(tx.poll(7, 499), Ok(Action::None));
    assert_eq!(tx.poll(7, 500), Ok(Action::Retransmit));
    assert_eq!(tx.deadline(), Some(1500));
    let bytes = response(180, Method::Invite);
    assert_eq!(
        tx.response(&Message::datagram(&bytes).unwrap(), 7, 600),
        Ok(Action::Provisional {
            status: 180,
            send_cancel: false
        })
    );
    assert_eq!(tx.deadline(), Some(32_000));
    assert_eq!(tx.poll(7, 32_000), Ok(Action::OutcomeUnknown));
}

#[test]
fn cancel_waits_for_provisional_and_late_success_requires_ack_bye() {
    let mut tx = transaction(Method::Invite, Transport::Datagram);
    assert_eq!(tx.cancel(), Ok(Cancel::WaitForProvisional));
    let provisional = response(100, Method::Invite);
    assert_eq!(
        tx.response(&Message::datagram(&provisional).unwrap(), 7, 100),
        Ok(Action::Provisional {
            status: 100,
            send_cancel: true
        })
    );
    assert_eq!(tx.cancel(), Ok(Cancel::AlreadyRequested));
    let success = response(200, Method::Invite);
    assert_eq!(
        tx.response(&Message::datagram(&success).unwrap(), 7, 200),
        Ok(Action::AckSuccess {
            terminate_dialog: true
        })
    );
    assert_eq!(
        tx.response(&Message::datagram(&success).unwrap(), 7, 300),
        Ok(Action::AckSuccess {
            terminate_dialog: true
        })
    );
    assert_eq!(tx.state(), State::Accepted);
    assert_eq!(tx.deadline(), Some(32_200));
    assert_eq!(tx.poll(7, 32_200), Ok(Action::Terminated));
}

#[test]
fn final_invite_failure_ack_is_repeated_without_extending_deadline() {
    let mut tx = transaction(Method::Invite, Transport::Datagram);
    let failure = response(487, Method::Invite);
    assert_eq!(
        tx.response(&Message::datagram(&failure).unwrap(), 7, 200),
        Ok(Action::AckFailure { status: 487 })
    );
    assert_eq!(
        tx.response(&Message::datagram(&failure).unwrap(), 7, 1000),
        Ok(Action::AckFailure { status: 487 })
    );
    assert_eq!(tx.deadline(), Some(32_200));
}

#[test]
fn cancel_transaction_cannot_complete_invite_and_generation_is_checked() {
    let mut tx = transaction(Method::Invite, Transport::Datagram);
    let wrong = response(200, Method::Cancel);
    assert_eq!(
        tx.response(&Message::datagram(&wrong).unwrap(), 7, 100),
        Err(Error::Stale)
    );
    let ok = response(200, Method::Invite);
    assert_eq!(
        tx.response(&Message::datagram(&ok).unwrap(), 8, 100),
        Err(Error::Stale)
    );
    assert_eq!(tx.state(), State::Calling);
    assert_eq!(tx.poll(7, 99), Err(Error::ClockRollback));
    assert_eq!(tx.state(), State::Terminated);
}

#[test]
fn reliable_transport_never_retransmits_and_unknown_is_not_success() {
    let mut tx = transaction(Method::Register, Transport::Stream);
    assert_eq!(tx.poll(7, 10_000), Ok(Action::None));
    assert_eq!(tx.transport_lost(), Action::OutcomeUnknown);
    assert_eq!(tx.poll(7, 40_000), Ok(Action::None));
    assert!(
        ClientTransaction::sent(
            Key::new("z9hG4bK-a", "c", 1, Method::Register).unwrap(),
            1,
            Transport::Stream,
            u64::MAX
        )
        .is_err()
    );
}

#[test]
fn non_invite_final_is_delivered_once_and_udp_completed_expires() {
    let mut tx = transaction(Method::Message, Transport::Datagram);
    let ok = response(202, Method::Message);
    assert_eq!(
        tx.response(&Message::datagram(&ok).unwrap(), 7, 200),
        Ok(Action::Final { status: 202 })
    );
    assert_eq!(
        tx.response(&Message::datagram(&ok).unwrap(), 7, 300),
        Ok(Action::None)
    );
    assert_eq!(tx.poll(7, 5_200), Ok(Action::Terminated));
}

#[test]
fn registration_lifetime_only_records_response_expiry_and_challenge_does_not_bind() {
    let mut registration = RegistrationLifetime::new(3);
    registration.begin(3, 0).unwrap();
    registration.challenge(3, 10).unwrap();
    assert_eq!(registration.state(), RegistrationPhase::ChallengeRequired);
    assert_eq!(registration.poll(3, 20), Ok(false));
    registration.begin(3, 30).unwrap();
    registration.record_binding(3, 40, 60).unwrap();
    assert_eq!(registration.poll(3, 48_040), Ok(true));
    assert_eq!(registration.poll(3, 60_040), Ok(false));
    assert_eq!(registration.state(), RegistrationPhase::Expired);
}

const SDP: &str = "v=0\r\no=- 1234 2 IN IP4 192.0.2.1\r\ns=OGEN call\r\nc=IN IP4 192.0.2.1\r\nt=0 0\r\nm=audio 49170 RTP/AVP 96 97 101\r\na=rtpmap:96 AMR/8000\r\na=fmtp:96 octet-align=1\r\na=rtpmap:97 AMR-WB/16000\r\na=rtpmap:101 telephone-event/8000\r\na=ptime:20\r\na=sendrecv\r\n";

#[test]
fn sdp_amr_and_dtmf_offer_preserves_parameters() {
    let audio = sdp::parse(SDP).unwrap();
    assert_eq!(audio.port, 49170);
    assert_eq!(audio.formats().count(), 3);
    assert_eq!(audio.format(96).unwrap().parameters, Some("octet-align=1"));
    assert_eq!(audio.format(97).unwrap().clock_hz, Some(16000));
    assert_eq!(audio.format(101).unwrap().encoding, Some("telephone-event"));
    assert_eq!(audio.packet_time_ms, Some(20));
}

#[test]
fn sdp_media_ipv6_overrides_session_address_and_direction() {
    let input = "v=0\no=- 1 1 IN IP4 192.0.2.1\ns=-\nc=IN IP4 192.0.2.1\nt=0 0\na=sendonly\nm=audio 0 RTP/SAVP 0\nc=IN IP6 2001:db8::2\na=inactive\n";
    let audio = sdp::parse(input).unwrap();
    assert!(matches!(audio.address, sdp::Address::V6(_)));
    assert_eq!(audio.direction, sdp::Direction::Inactive);
    assert_eq!(audio.port, 0);
}

#[test]
fn sdp_ambiguous_and_incomplete_payloads_are_rejected() {
    assert_eq!(
        sdp::parse(&SDP.replace("a=rtpmap:97 AMR-WB/16000\r\n", "")).err(),
        Some(Error::Missing)
    );
    assert_eq!(
        sdp::parse(&SDP.replace("a=ptime:20", "a=ptime:20\r\na=ptime:40")).err(),
        Some(Error::Duplicate)
    );
    assert_eq!(
        sdp::parse(&SDP.replace(" 96 97 101", " 96 96 101")).err(),
        Some(Error::Duplicate)
    );
    assert_eq!(
        sdp::parse(&SDP.replace("49170", "65536")).err(),
        Some(Error::Syntax)
    );
    assert_eq!(
        sdp::parse(&format!("{SDP}m=audio 9000 RTP/AVP 0\r\n")).err(),
        Some(Error::Unsupported)
    );
}

#[test]
fn all_truncations_and_mutations_are_bounded() {
    for length in 0..INVITE.len() {
        let _ = Message::datagram(&INVITE[..length]);
    }
    for index in 0..INVITE.len() {
        let mut bytes = INVITE.to_vec();
        bytes[index] = 0;
        let _ = Message::datagram(&bytes);
    }
    for length in 0..SDP.len() {
        let _ = sdp::parse(&SDP[..length]);
    }
}

#[test]
fn sdp_encoder_emits_known_wire_description_and_rejects_injection() {
    let formats = [sdp::Format {
        payload: 96,
        encoding: Some("AMR-WB"),
        clock_hz: Some(16000),
        channels: 1,
        parameters: Some("octet-align=1"),
    }];
    let description = |formats| sdp::Description {
        session_id: 123,
        revision: 2,
        address: sdp::Address::V4(core::net::Ipv4Addr::new(192, 0, 2, 1)),
        port: 49170,
        profile: sdp::Profile::Avp,
        direction: sdp::Direction::SendRecv,
        packet_time_ms: Some(20),
        formats,
    };
    let mut output = [0; 512];
    let wire = sdp::encode(&description(&formats), &mut output).unwrap();
    assert_eq!(
        wire,
        "v=0\r\no=- 123 2 IN IP4 192.0.2.1\r\ns=-\r\nc=IN IP4 192.0.2.1\r\nt=0 0\r\nm=audio 49170 RTP/AVP 96\r\na=sendrecv\r\na=rtpmap:96 AMR-WB/16000/1\r\na=fmtp:96 octet-align=1\r\na=ptime:20\r\n"
    );
    assert_eq!(
        sdp::parse(wire).unwrap().format(96).unwrap().parameters,
        Some("octet-align=1")
    );
    let mut short = [0; 24];
    assert_eq!(
        sdp::encode(&description(&formats), &mut short),
        Err(Error::Capacity)
    );
    assert!(short.iter().all(|b| *b == 0));
    let mut malicious = formats;
    malicious[0].parameters = Some("octet-align=1\r\nm=audio 1 RTP/AVP 0");
    assert_eq!(
        sdp::encode(&description(&malicious), &mut output),
        Err(Error::Syntax)
    );
}
