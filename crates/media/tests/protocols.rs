use gen_media::{
    Error, dtmf,
    jitter::{Buffer, Configuration, Playout},
    rtcp,
    rtp::{self, Extension, Header, Packet},
};

fn header(sequence: u16, timestamp: u32) -> Header {
    Header {
        marker: false,
        payload_type: 96,
        sequence,
        timestamp,
        ssrc: 0x1020_3040,
    }
}
fn packet(sequence: u16, timestamp: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; payload.len() + 12];
    let len = rtp::encode(header(sequence, timestamp), &[], None, payload, &mut bytes).unwrap();
    bytes.truncate(len);
    bytes
}
fn buffer<const N: usize>() -> Buffer<N> {
    Buffer::new(Configuration {
        generation: 2,
        ssrc: 0x1020_3040,
        payload_type: 96,
        clock_hz: 8000,
        frame_ms: 20,
        target_delay_ms: 40,
    })
    .unwrap()
}

#[test]
fn rtp_known_network_bytes_and_round_trip() {
    let wire = [
        0x80, 0xe0, 0x12, 0x34, 0x00, 0x00, 0x00, 0xa0, 0x10, 0x20, 0x30, 0x40, 0xaa, 0xbb,
    ];
    let parsed = Packet::parse(&wire).unwrap();
    assert!(parsed.header.marker);
    assert_eq!(parsed.header.payload_type, 96);
    assert_eq!(parsed.header.sequence, 0x1234);
    assert_eq!(parsed.header.timestamp, 160);
    assert_eq!(parsed.header.ssrc, 0x1020_3040);
    assert_eq!(parsed.payload, &[0xaa, 0xbb]);
    let mut out = [0; 14];
    assert_eq!(
        rtp::encode(parsed.header, &[], None, parsed.payload, &mut out),
        Ok(14)
    );
    assert_eq!(wire, out);
}

#[test]
fn rtp_csrc_extension_and_padding_are_checked() {
    let mut wire = [0; 64];
    let length = rtp::encode(
        header(7, 160),
        &[1, 2],
        Some(Extension {
            profile: 0xbede,
            data: &[0x10, 1, 0, 0],
        }),
        &[3, 4],
        &mut wire,
    )
    .unwrap();
    let parsed = Packet::parse(&wire[..length]).unwrap();
    assert_eq!(parsed.csrc().collect::<Vec<_>>(), vec![1, 2]);
    assert_eq!(parsed.extension.unwrap().profile, 0xbede);
    assert_eq!(parsed.payload, &[3, 4]);
    wire[0] |= 0x20;
    wire[length] = 0;
    wire[length + 1] = 2;
    assert_eq!(Packet::parse(&wire[..length + 2]).unwrap().payload, &[3, 4]);
    wire[length + 1] = 0;
    assert_eq!(
        Packet::parse(&wire[..length + 2]).err(),
        Some(Error::Syntax)
    );
    wire[length + 1] = 255;
    assert_eq!(
        Packet::parse(&wire[..length + 2]).err(),
        Some(Error::Syntax)
    );
}

#[test]
fn rtp_short_bad_version_and_extension_lengths_fail() {
    let mut bytes = packet(1, 0, &[4]);
    for len in 0..12 {
        assert_eq!(Packet::parse(&bytes[..len]).err(), Some(Error::Truncated));
    }
    bytes[0] = 0x40;
    assert_eq!(Packet::parse(&bytes).err(), Some(Error::Version));
    bytes[0] = 0x9f;
    assert_eq!(Packet::parse(&bytes).err(), Some(Error::Truncated));
    let mut bytes = packet(1, 0, &[0, 1, 0xff, 0xff]);
    bytes[0] = 0x90;
    assert_eq!(Packet::parse(&bytes).err(), Some(Error::Truncated));
}

#[test]
fn rtcp_report_signed_loss_and_boundaries() {
    let report = rtcp::Report {
        ssrc: 42,
        fraction_lost: 5,
        cumulative_lost: -2,
        extended_highest_sequence: 65537,
        jitter: 12,
        last_sender_report: 0x1234,
        delay_since_last_report: 500,
    };
    let mut out = [0; 32];
    assert_eq!(
        rtcp::encode_receiver_report(11, &[report], &mut out),
        Ok(32)
    );
    assert_eq!(&out[..8], &[0x81, 201, 0, 7, 0, 0, 0, 11]);
    assert_eq!(&out[13..16], &[0xff, 0xff, 0xfe]);
    let packet = rtcp::Compound::new(&out, false).next().unwrap().unwrap();
    assert_eq!(packet.reports().unwrap().next(), Some(Ok(report)));
    for len in 1..out.len() {
        assert!(
            rtcp::Compound::new(&out[..len], false)
                .next()
                .unwrap()
                .is_err()
        );
    }
}

#[test]
fn rtcp_rejects_wrong_first_packet_and_nonfinal_padding() {
    let sdes = [0x80, 202, 0, 0];
    assert_eq!(
        rtcp::Compound::new(&sdes, false).next().unwrap().err(),
        Some(Error::Syntax)
    );
    assert!(rtcp::Compound::new(&sdes, true).next().unwrap().is_ok());
    let bytes = [0xa0, 201, 0, 2, 0, 0, 0, 1, 0, 0, 0, 4, 0x80, 202, 0, 0];
    assert_eq!(
        rtcp::Compound::new(&bytes, false).next().unwrap().err(),
        Some(Error::Syntax)
    );
    let mut iter = rtcp::Compound::new(&[0, 0], false);
    assert_eq!(iter.next().unwrap().err(), Some(Error::Truncated));
    assert!(iter.next().is_none());
}

#[test]
fn dtmf_end_retransmissions_do_not_repeat_the_key() {
    let end = dtmf::Event::from_key('#', true, 10, 1600).unwrap();
    assert_eq!(end.encode(), Ok([11, 0x8a, 6, 0x40]));
    assert_eq!(dtmf::Event::parse(&end.encode().unwrap()), Ok(end));
    let mut receiver = dtmf::Receiver::default();
    assert_eq!(
        receiver.receive(
            100,
            dtmf::Event {
                end: false,
                duration: 800,
                ..end
            }
        ),
        Ok(false)
    );
    assert_eq!(receiver.receive(100, end), Ok(true));
    assert_eq!(receiver.receive(100, end), Ok(false));
    assert_eq!(
        receiver.receive(100, dtmf::Event { end: false, ..end }),
        Err(Error::Late)
    );
    assert_eq!(receiver.receive(99, end), Err(Error::Late));
    assert_eq!(receiver.receive(200, end), Ok(true));
    assert_eq!(dtmf::Event::parse(&[11, 0xca, 1, 0]), Err(Error::Syntax));
}

#[test]
fn jitter_reorders_without_allocations_or_modulo_slot_aliasing() {
    let mut jitter = buffer::<5>(); // non-power-of-two across sequence wrap
    for (sequence, timestamp, now) in [(65534, 0, 0), (0, 320, 5), (65535, 160, 10), (1, 480, 15)] {
        let bytes = packet(sequence, timestamp, &[sequence as u8]);
        jitter.push(2, now, Packet::parse(&bytes).unwrap()).unwrap();
    }
    let mut out = [0; 20];
    assert_eq!(
        jitter.pop(2, 39, &mut out),
        Ok(Playout::Pending { at_ms: 40 })
    );
    for (sequence, timestamp, now) in [
        (65534, 0, 40),
        (65535, 160, 60),
        (0, 320, 80),
        (1, 480, 100),
    ] {
        assert_eq!(
            jitter.pop(2, now, &mut out),
            Ok(Playout::Frame {
                length: 1,
                sequence,
                timestamp
            })
        );
        assert_eq!(out[0], sequence as u8);
    }
    assert_eq!(jitter.statistics().played, 4);
}

#[test]
fn jitter_missing_duplicate_late_source_and_capacity_are_distinct() {
    let mut jitter = buffer::<4>();
    let first = packet(100, 0, &[1, 2]);
    jitter.push(2, 0, Packet::parse(&first).unwrap()).unwrap();
    assert_eq!(
        jitter.push(2, 1, Packet::parse(&first).unwrap()),
        Err(Error::Duplicate)
    );
    let far = packet(104, 640, &[4]);
    assert_eq!(
        jitter.push(2, 2, Packet::parse(&far).unwrap()),
        Err(Error::TooEarly)
    );
    let third = packet(102, 320, &[3]);
    jitter.push(2, 3, Packet::parse(&third).unwrap()).unwrap();
    assert_eq!(
        jitter.push(3, 4, Packet::parse(&third).unwrap()),
        Err(Error::WrongSource)
    );
    let mut out = [0; 1];
    assert_eq!(jitter.pop(2, 40, &mut out), Err(Error::Capacity));
    assert_eq!(jitter.queued(), 2);
    let mut out = [0; 8];
    assert!(matches!(
        jitter.pop(2, 40, &mut out),
        Ok(Playout::Frame { sequence: 100, .. })
    ));
    assert_eq!(
        jitter.push(2, 41, Packet::parse(&first).unwrap()),
        Err(Error::Late)
    );
    assert_eq!(
        jitter.pop(2, 60, &mut out),
        Ok(Playout::Missing {
            sequence: 101,
            timestamp: 160
        })
    );
    assert!(matches!(
        jitter.pop(2, 80, &mut out),
        Ok(Playout::Frame { sequence: 102, .. })
    ));
}

#[test]
fn jitter_clears_on_clock_rollback_and_eventually_idles_on_silence() {
    let mut jitter = buffer::<4>();
    let first = packet(1, u32::MAX - 159, &[1]);
    jitter.push(2, 10, Packet::parse(&first).unwrap()).unwrap();
    let mut out = [0; 8];
    assert_eq!(jitter.pop(2, 9, &mut out), Err(Error::ClockRollback));
    assert_eq!(jitter.queued(), 0);
    jitter.push(2, 10, Packet::parse(&first).unwrap()).unwrap();
    assert!(matches!(
        jitter.pop(2, 50, &mut out),
        Ok(Playout::Frame { .. })
    ));
    assert_eq!(
        jitter.pop(2, 70, &mut out),
        Ok(Playout::Missing {
            sequence: 2,
            timestamp: 0
        })
    );
    for now in [90, 110, 130] {
        let _ = jitter.pop(2, now, &mut out).unwrap();
    }
    assert_eq!(jitter.deadline(), None);
    assert_eq!(jitter.pop(2, 150, &mut out), Ok(Playout::Idle));
}

#[test]
fn packet_mutations_and_truncations_do_not_panic() {
    let original = packet(0, 0, &[0; 64]);
    for at in 0..original.len() {
        for value in [0, 0x10, 0x20, 0x7f, 0xff] {
            let mut bytes = original.clone();
            bytes[at] = value;
            let _ = Packet::parse(&bytes);
            let _ = rtcp::Compound::new(&bytes, true).collect::<Vec<_>>();
        }
    }
}
