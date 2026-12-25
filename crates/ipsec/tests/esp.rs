use aes_gcm::{Aes128Gcm, KeyInit, Nonce, aead::AeadInPlace};
use gen_ipsec::{Configuration, Error, Inbound, Outbound};
use zeroize::Zeroizing;

const KEY: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
const SALT: [u8; 4] = [0xa0, 0xa1, 0xa2, 0xa3];
fn config() -> Configuration {
    Configuration {
        spi: 0x1020_3040,
        generation: 9,
        expires_at_ms: 60_000,
        max_packets: 1000,
        max_bytes: 100_000,
    }
}
fn inbound() -> Inbound {
    Inbound::new(config(), Zeroizing::new(KEY), SALT, 0).unwrap()
}
fn outbound() -> Outbound {
    Outbound::new(config(), Zeroizing::new(KEY), SALT, 0).unwrap()
}

fn manual_packet(sequence: u32, plaintext: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&config().spi.to_be_bytes());
    out.extend_from_slice(&sequence.to_be_bytes());
    out.extend_from_slice(&u64::from(sequence).to_be_bytes());
    let mut nonce = [0; 12];
    nonce[..4].copy_from_slice(&SALT);
    nonce[4..].copy_from_slice(&out[8..]);
    let cipher = Aes128Gcm::new_from_slice(&KEY).unwrap();
    let mut data = plaintext.to_vec();
    let tag = cipher
        .encrypt_in_place_detached(Nonce::from_slice(&nonce), &out[..8], &mut data)
        .unwrap();
    out.extend_from_slice(&data);
    out.extend_from_slice(&tag);
    out
}

#[test]
fn independently_generated_aesgcm_packet_matches_wire_bytes() {
    // Generated with Python cryptography AESGCM (OpenSSL), not this transform:
    // AESGCM(bytes(range(16))).encrypt(a0a1a2a3 || u64be(1),
    //     deadbeef01020211, 10203040 || u32be(1)).
    let expected = [
        0x10, 0x20, 0x30, 0x40, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0x98, 0xdc, 0xa2, 0x1d, 0x6d,
        0x86, 0x75, 0x41, 0xd5, 0x09, 0x38, 0xb7, 0x52, 0x01, 0x88, 0x7e, 0xe8, 0x2a, 0xd4, 0x6f,
        0xe5, 0x79, 0x20, 0xc6,
    ];
    let mut packet = [0; 100];
    let len = outbound()
        .seal(9, 1, 17, &[0xde, 0xad, 0xbe, 0xef], &mut packet)
        .unwrap();
    assert_eq!(&packet[..len], &expected);
    let mut scratch = [0xaa; 100];
    let mut receiver = inbound();
    let authenticated = receiver.open(9, 2, &expected, &mut scratch).unwrap();
    assert_eq!(authenticated.payload, &[0xde, 0xad, 0xbe, 0xef]);
    assert_eq!(authenticated.next_header, 17);
    assert_eq!(authenticated.sequence, 1);
    assert_eq!(&scratch[4..8], &[0; 4]);
}

#[test]
fn payload_sizes_padding_and_explicit_iv_are_exact() {
    let mut sender = outbound();
    let mut receiver = inbound();
    for length in 0..32 {
        let payload = vec![length as u8; length];
        let mut packet = [0; 100];
        let size = sender
            .seal(9, length as u64, 41, &payload, &mut packet)
            .unwrap();
        assert_eq!(size % 4, 0);
        assert_eq!(&packet[8..16], &((length + 1) as u64).to_be_bytes());
        let mut scratch = [0; 100];
        let opened = receiver
            .open(9, length as u64, &packet[..size], &mut scratch)
            .unwrap();
        assert_eq!(opened.payload, payload);
        assert_eq!(opened.next_header, 41);
    }
}

#[test]
fn authentication_failure_erases_scratch_and_does_not_advance_replay() {
    let valid = manual_packet(1, &[1, 2, 0, 17]);
    let mut receiver = inbound();
    let mut corrupted = valid.clone();
    corrupted[16] ^= 0x80;
    let mut scratch = [0xaa; 64];
    assert_eq!(
        receiver.open(9, 1, &corrupted, &mut scratch).err(),
        Some(Error::Authentication)
    );
    assert_eq!(&scratch[..4], &[0; 4]);
    assert_eq!(
        receiver.open(9, 2, &valid, &mut scratch).unwrap().payload,
        &[1, 2]
    );
    assert_eq!(
        receiver.open(9, 3, &valid, &mut scratch).err(),
        Some(Error::Replay)
    );
}

#[test]
fn replay_window_handles_reordering_exact_edges_and_far_jump() {
    let mut receiver = inbound();
    let mut scratch = [0; 64];
    for sequence in [130, 3, 129, 258, 257] {
        let packet = manual_packet(sequence, &[1, 2, 0, 17]);
        assert_eq!(
            receiver
                .open(9, u64::from(sequence.max(300)), &packet, &mut scratch)
                .unwrap()
                .sequence,
            sequence
        );
    }
    for sequence in [0, 130, 129, 258, 1] {
        let packet = manual_packet(sequence, &[1, 2, 0, 17]);
        assert_eq!(
            receiver.open(9, 300, &packet, &mut scratch).err(),
            Some(Error::Replay)
        );
    }
}

#[test]
fn padding_is_verified_after_authentication_and_never_published() {
    let mut receiver = inbound();
    let malformed = manual_packet(1, &[9, 8, 2, 17]);
    let mut scratch = [0xaa; 64];
    assert_eq!(
        receiver.open(9, 1, &malformed, &mut scratch).err(),
        Some(Error::Padding)
    );
    assert_eq!(&scratch[..4], &[0; 4]);
    let valid = manual_packet(1, &[1, 2, 2, 17]);
    assert!(
        receiver
            .open(9, 2, &valid, &mut scratch)
            .unwrap()
            .payload
            .is_empty()
    );
}

#[test]
fn wrong_generation_spi_and_expiry_do_not_release_payload() {
    let mut receiver = inbound();
    let packet = manual_packet(1, &[1, 2, 0, 17]);
    let mut scratch = [0; 100];
    assert_eq!(
        receiver.open(10, 1, &packet, &mut scratch).err(),
        Some(Error::WrongAssociation)
    );
    let mut wrong_spi = packet.clone();
    wrong_spi[0] ^= 1;
    assert_eq!(
        receiver.open(9, 1, &wrong_spi, &mut scratch).err(),
        Some(Error::WrongAssociation)
    );
    assert_eq!(
        receiver.open(9, 60_000, &packet, &mut scratch).err(),
        Some(Error::Expired)
    );
    assert_eq!(
        receiver.open(9, 60_001, &packet, &mut scratch).err(),
        Some(Error::Revoked)
    );
}

#[test]
fn packet_and_byte_limits_require_new_association() {
    let mut one = config();
    one.max_packets = 1;
    let mut sender = Outbound::new(one, Zeroizing::new(KEY), SALT, 0).unwrap();
    let mut packet = [0; 100];
    sender.seal(9, 1, 17, &[1], &mut packet).unwrap();
    assert_eq!(
        sender.seal(9, 2, 17, &[1], &mut packet),
        Err(Error::Exhausted)
    );
    assert_eq!(
        sender.seal(9, 3, 17, &[1], &mut packet),
        Err(Error::Revoked)
    );
    let mut small = config();
    small.max_bytes = 35;
    let mut sender = Outbound::new(small, Zeroizing::new(KEY), SALT, 0).unwrap();
    assert_eq!(
        sender.seal(9, 1, 17, &[], &mut packet),
        Err(Error::Exhausted)
    );
}

#[test]
fn forged_large_packet_cannot_exhaust_inbound_byte_budget() {
    let mut limited = config();
    limited.max_bytes = 36;
    let mut receiver = Inbound::new(limited, Zeroizing::new(KEY), SALT, 0).unwrap();
    let mut forged = manual_packet(1, &[0; 100]);
    forged[20] ^= 1;
    let mut scratch = [0; 256];
    assert_eq!(
        receiver.open(9, 1, &forged, &mut scratch).err(),
        Some(Error::Authentication)
    );
    let valid = manual_packet(1, &[1, 2, 0, 17]);
    assert!(receiver.open(9, 2, &valid, &mut scratch).is_ok());
}

#[test]
fn undersized_output_does_not_consume_outbound_nonce_or_inbound_replay() {
    let mut sender = outbound();
    let mut short = [0; 4];
    assert_eq!(
        sender.seal(9, 1, 17, &[1], &mut short),
        Err(Error::Capacity)
    );
    let mut packet = [0; 100];
    let length = sender.seal(9, 1, 17, &[1, 2, 3, 4], &mut packet).unwrap();
    assert_eq!(&packet[4..8], &[0, 0, 0, 1]);
    let mut receiver = inbound();
    assert_eq!(
        receiver.open(9, 1, &packet[..length], &mut short).err(),
        Some(Error::Capacity)
    );
    let mut scratch = [0; 100];
    assert!(receiver.open(9, 2, &packet[..length], &mut scratch).is_ok());
}

#[test]
fn clock_rollback_and_explicit_revocation_are_terminal() {
    let mut sender = outbound();
    let mut output = [0; 100];
    sender.seal(9, 10, 17, &[], &mut output).unwrap();
    assert_eq!(
        sender.seal(9, 9, 17, &[], &mut output),
        Err(Error::ClockRollback)
    );
    assert_eq!(
        sender.seal(9, 11, 17, &[], &mut output),
        Err(Error::Revoked)
    );
    let mut receiver = inbound();
    receiver.revoke();
    assert_eq!(
        receiver
            .open(9, 1, &manual_packet(1, &[1, 2, 0, 17]), &mut output)
            .err(),
        Some(Error::Revoked)
    );
}
