use gen_connectivity::{
    Failure,
    wire::{bluetooth, mtp, ncm, wifi},
};
use gen_hal::connectivity::{BluetoothSnapshot, UsbSnapshot, WifiSnapshot};

#[test]
fn projection_and_packet_metadata_have_explicit_small_bounds() {
    assert!(core::mem::size_of::<WifiSnapshot>() <= 8192);
    assert!(core::mem::size_of::<BluetoothSnapshot>() <= 4096);
    assert!(core::mem::size_of::<UsbSnapshot>() <= 256);
    assert!(core::mem::size_of::<ncm::Ntb<'_>>() <= 1024);
}

#[test]
fn advertising_fields_use_byte_lengths_and_stop_on_malformed_data() {
    let fields: Vec<_> =
        bluetooth::AdvertisingData::new(&[2, 1, 6, 5, 9, b'T', b'e', b's', b't', 0, 0])
            .unwrap()
            .collect();
    assert_eq!(
        fields,
        vec![
            Ok(bluetooth::AdvertisingField {
                kind: 1,
                value: &[6]
            }),
            Ok(bluetooth::AdvertisingField {
                kind: 9,
                value: b"Test"
            })
        ]
    );
    let mut invalid = bluetooth::AdvertisingData::new(&[5, 9, b'A']).unwrap();
    assert_eq!(invalid.next(), Some(Err(Failure::Invalid)));
    assert_eq!(invalid.next(), None);
    assert_eq!(
        bluetooth::AdvertisingData::new(&[0, 1]).unwrap().next(),
        Some(Err(Failure::Invalid))
    );
    assert!(bluetooth::AdvertisingData::new(&[0; 1651]).is_err());
}

#[test]
fn hci_reset_command_and_controller_completion_match_wire_bytes() {
    let mut encoded = [0xaa; 12];
    assert_eq!(bluetooth::encode_command(0x0c03, &[], &mut encoded), Ok(3));
    assert_eq!(&encoded[..3], &[3, 12, 0]);
    let response = bluetooth::HciEvent::decode(&[0x0e, 4, 1, 3, 12, 0]).unwrap();
    assert_eq!(response.command_complete(), Ok((1, 0x0c03, &[0][..])));
    assert!(bluetooth::HciEvent::decode(&[0x0e, 4, 1, 3, 12]).is_err());
}

fn rsn() -> Vec<u8> {
    // RSN v1, group CCMP, one pairwise CCMP, WPA2-PSK, MFPC.
    vec![
        1, 0, 0, 15, 172, 4, 1, 0, 0, 15, 172, 4, 1, 0, 0, 15, 172, 2, 128, 0,
    ]
}

#[test]
fn rsn_keeps_exact_suites_and_rejects_truncated_optional_sections() {
    let bytes = rsn();
    let value = wifi::Rsn::decode(&bytes).unwrap();
    assert_eq!(value.group_cipher, wifi::Suite::CCMP128);
    assert_eq!(value.pairwise[0], Some(wifi::Suite::CCMP128));
    assert_eq!(value.authentication[0], Some(wifi::Suite::PSK));
    assert!(value.management_protection_capable());
    assert!(!value.management_protection_required());
    assert!(wifi::Rsn::decode(&bytes[..18]).is_ok()); // optional capabilities omitted
    for len in 0..18 {
        assert!(wifi::Rsn::decode(&bytes[..len]).is_err(), "length={len}");
    }
    assert!(wifi::Rsn::decode(&bytes[..19]).is_err());
    let mut bad = bytes.clone();
    bad[18] = 64;
    assert!(wifi::Rsn::decode(&bad).is_err()); // MFPR without MFPC
    bad = bytes.clone();
    bad.extend_from_slice(&[1, 0]);
    assert!(wifi::Rsn::decode(&bad).is_err()); // missing PMKID
    bad = bytes;
    bad[17] = 99;
    assert_eq!(
        wifi::Rsn::decode(&bad).unwrap().authentication[0],
        Some(wifi::Suite([0, 15, 172, 99]))
    );
}

#[test]
fn information_elements_and_eapol_lengths_are_checked_before_borrow() {
    let elements: Vec<_> = wifi::InformationElements::new(&[0, 3, b'a', b'b', b'c', 1, 1, 2])
        .unwrap()
        .collect();
    assert_eq!(
        elements[0],
        Ok(wifi::InformationElement {
            id: 0,
            data: b"abc"
        })
    );
    assert!(
        wifi::InformationElements::new(&[0, 255, 1])
            .unwrap()
            .next()
            .unwrap()
            .is_err()
    );
    assert!(wifi::Eapol::decode(&[2, 1, 0, 0]).is_ok());
    assert!(wifi::Eapol::decode(&[2, 1, 0, 1, 0]).is_err());
    let mut packet = [0; 99];
    packet[..4].copy_from_slice(&[2, 3, 0, 95]);
    packet[4] = 2;
    packet[4 + 12] = 7;
    let key = wifi::Eapol::decode(&packet).unwrap().rsn_key().unwrap();
    assert_eq!(key.replay_counter, 7);
    assert_eq!(key.key_data, &[]);
    packet[98] = 1;
    assert!(wifi::Eapol::decode(&packet).unwrap().rsn_key().is_err());
}

#[test]
fn ncm_round_trip_preserves_frames_and_all_padding_is_zeroed() {
    let first = [1; 63];
    let second = [2; 14];
    let mut output = [0xaa; 256];
    let length = ncm::encode(37, &[&first, &second], &mut output, 1514).unwrap();
    assert_eq!(&output[..4], b"NCMH");
    assert_eq!(&output[12..16], b"NCM0");
    let ntb = ncm::Ntb::decode(&output[..length], 1514).unwrap();
    assert_eq!(ntb.sequence, 37);
    let frames: Vec<_> = ntb.datagrams().collect();
    assert_eq!(frames, [&first[..], &second[..]]);
    for len in 0..length {
        assert!(ncm::Ntb::decode(&output[..len], 1514).is_err());
    }
    assert_eq!(output[length], 0xaa);
}

#[test]
fn ncm_decodes_external_layout_and_rejects_metadata_alias_and_cycles() {
    // NTH16 seq1, block length42, NDP16 at12, one14-byte Ethernet frame at28.
    let packet = [
        b'N', b'C', b'M', b'H', 12, 0, 1, 0, 42, 0, 12, 0, b'N', b'C', b'M', b'0', 16, 0, 0, 0, 28,
        0, 14, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 1, 2, 0, 0, 0, 0, 2, 8, 0,
    ];
    let decoded = ncm::Ntb::decode(&packet, 1514).unwrap();
    assert_eq!(decoded.datagrams().collect::<Vec<_>>(), [&packet[28..][..]]);
    let mut bad = packet;
    bad[18] = 12;
    assert!(ncm::Ntb::decode(&bad, 1514).is_err());
    bad = packet;
    bad[20] = 12;
    assert!(ncm::Ntb::decode(&bad, 1514).is_err());
    bad = packet;
    bad[24] = 28;
    assert!(ncm::Ntb::decode(&bad, 1514).is_err());
    bad = packet;
    bad[15] = b'1';
    assert!(matches!(
        ncm::Ntb::decode(&bad, 1514),
        Err(Failure::Unsupported)
    ));
    // Exhaust every single-byte corruption: parser must stay bounded and never panic.
    for i in 0..packet.len() {
        for value in [0, 1, 127, 255] {
            bad = packet;
            bad[i] = value;
            let _ = ncm::Ntb::decode(&bad, 1514);
        }
    }
}

#[test]
fn ncm_encoder_validates_before_touching_output() {
    let mut output = [0xaa; 32];
    let before = output;
    assert_eq!(
        ncm::encode(0, &[&[0; 14]], &mut output, 1514),
        Err(Failure::Capacity)
    );
    assert_eq!(output, before);
    assert_eq!(
        ncm::encode(0, &[&[0; 13]], &mut output, 1514),
        Err(Failure::Invalid)
    );
    assert_eq!(output, before);
}

#[test]
fn mtp_parses_real_get_device_info_and_enforces_matching_data_phase() {
    let raw = [12, 0, 0, 0, 1, 0, 1, 16, 1, 0, 0, 0];
    let header = mtp::Header::decode(&raw, 4096).unwrap();
    assert_eq!(
        header,
        mtp::Header {
            length: 12,
            kind: mtp::Kind::Command,
            code: 0x1001,
            transaction: 1
        }
    );
    let mut session = mtp::Session::new();
    session.open(9, 7).unwrap();
    session.begin(7, header).unwrap();
    assert_eq!(session.begin(7, header), Err(Failure::Busy));
    assert!(
        session
            .accept_data(
                7,
                mtp::Header {
                    kind: mtp::Kind::Data,
                    code: 0x1009,
                    ..header
                }
            )
            .is_err()
    );
    session
        .accept_data(
            7,
            mtp::Header {
                kind: mtp::Kind::Data,
                ..header
            },
        )
        .unwrap();
    assert_eq!(session.finish(7, 2), Err(Failure::Stale));
    session.finish(7, 1).unwrap();
    assert_eq!(session.begin(7, header), Err(Failure::Invalid));
}

#[test]
fn mtp_selected_objects_do_not_cross_security_generations_or_sessions() {
    let mut session = mtp::Session::new();
    session.open(1, 99).unwrap();
    session.select(99, mtp::ObjectHandle(4)).unwrap();
    assert!(session.permits(99, mtp::ObjectHandle(4)));
    assert!(!session.permits(98, mtp::ObjectHandle(4)));
    assert!(!session.permits(99, mtp::ObjectHandle(5)));
    session.close();
    assert_eq!(session.objects().count(), 0);
    session.open(2, 100).unwrap();
    assert!(!session.permits(100, mtp::ObjectHandle(4)));
}

#[test]
fn mtp_rejects_invalid_control_container_lengths_and_types() {
    let mut raw = [12, 0, 0, 0, 1, 0, 1, 16, 1, 0, 0, 0];
    for len in 0..12 {
        assert!(mtp::Header::decode(&raw[..len], 4096).is_err());
    }
    raw[0] = 11;
    assert!(mtp::Header::decode(&raw, 4096).is_err());
    raw[0] = 33;
    assert!(mtp::Header::decode(&raw, 4096).is_err());
    raw[0] = 13;
    assert!(mtp::Header::decode(&raw, 4096).is_err());
    raw[0] = 12;
    raw[4] = 9;
    assert!(mtp::Header::decode(&raw, 4096).is_err());
}
