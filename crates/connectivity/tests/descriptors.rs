use gen_connectivity::{
    Failure,
    descriptors::{
        DEVICE_LENGTH, DescriptorSet, Endpoints, Functions, Identity, MAX_CONFIGURATION_LENGTH,
        MAX_STRING_LENGTH, Ncm, Speed, Strings,
    },
};

const STRINGS: Strings<'static> = Strings {
    language_id: 0x0409,
    manufacturer: "Test",
    product: "USB",
    serial: "001",
};

fn endpoints() -> Endpoints {
    Endpoints::new(1, 1, 2).unwrap()
}
fn ncm() -> Ncm {
    Ncm::new(
        Endpoints::new(3, 3, 4).unwrap(),
        [2, 0, 0x12, 0xab, 0xcd, 0xef],
        1514,
    )
    .unwrap()
}
fn set(functions: Functions, speed: Speed) -> DescriptorSet<'static> {
    // Identity is supplied by this fixture only, never a runtime default.
    DescriptorSet::new(
        Identity::new(0x1234, 0x5678, 0x0102).unwrap(),
        speed,
        101,
        functions,
        STRINGS,
    )
    .unwrap()
}
fn records(bytes: &[u8]) -> Vec<&[u8]> {
    let mut records = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let length = usize::from(bytes[at]);
        assert!(length >= 2);
        assert!(at + length <= bytes.len());
        records.push(&bytes[at..at + length]);
        at += length;
    }
    assert_eq!(at, bytes.len());
    records
}

#[test]
fn charge_only_exposes_only_ep0_and_supplied_device_identity() {
    let set = set(Functions::ChargeOnly, Speed::Full);
    let mut output = [0xa5; 64];
    assert_eq!(set.encode_device(&mut output).unwrap(), DEVICE_LENGTH);
    assert_eq!(
        &output[..18],
        &[
            18, 1, 0, 2, 0, 0, 0, 64, 0x34, 0x12, 0x78, 0x56, 2, 1, 1, 2, 3, 1
        ]
    );
    assert!(output[18..].iter().all(|b| *b == 0xa5));
    output.fill(0xa5);
    assert_eq!(set.configuration_length(), 9);
    assert_eq!(set.encode_configuration(&mut output).unwrap(), 9);
    assert_eq!(&output[..9], &[9, 2, 9, 0, 0, 1, 0, 0x80, 51]);
    assert!(output[9..].iter().all(|b| *b == 0xa5));
    assert_eq!(
        set.encode_string(4, 0x0409, &mut output),
        Err(Failure::Unsupported)
    );
}

#[test]
fn mtp_full_speed_fixture_has_still_image_class_and_three_endpoints() {
    let set = set(Functions::Mtp(endpoints()), Speed::Full);
    let mut output = [0; MAX_CONFIGURATION_LENGTH];
    let length = set.encode_configuration(&mut output).unwrap();
    assert_eq!(length, 39);
    assert_eq!(
        &output[..length],
        &[
            9, 2, 39, 0, 1, 1, 0, 0x80, 51, 9, 4, 0, 0, 3, 6, 1, 1, 0, 7, 5, 0x81, 2, 64, 0, 0, 7,
            5, 0x01, 2, 64, 0, 0, 7, 5, 0x82, 3, 28, 0, 32,
        ]
    );
}

#[test]
fn ncm_full_speed_fixture_includes_union_ethernet_and_alternate_settings() {
    let set = set(Functions::Ncm(ncm()), Speed::Full);
    let mut output = [0; MAX_CONFIGURATION_LENGTH];
    let length = set.encode_configuration(&mut output).unwrap();
    assert_eq!(length, 94);
    assert_eq!(
        &output[..length],
        &[
            9, 2, 94, 0, 2, 1, 0, 0x80, 51, 8, 11, 0, 2, 2, 0x0d, 0, 0, 9, 4, 0, 0, 1, 2, 0x0d, 0,
            0, 5, 0x24, 0, 0x20, 1, 5, 0x24, 6, 0, 1, 13, 0x24, 0x0f, 4, 0, 0, 0, 0, 0xea, 5, 0, 0,
            0, 6, 0x24, 0x1a, 0, 1, 0, 7, 5, 0x84, 3, 16, 0, 32, 9, 4, 1, 0, 0, 0x0a, 0, 1, 0, 9,
            4, 1, 1, 2, 0x0a, 0, 1, 0, 7, 5, 0x83, 2, 64, 0, 0, 7, 5, 0x03, 2, 64, 0, 0,
        ]
    );
    set.encode_device(&mut output).unwrap();
    assert_eq!(&output[4..7], &[0xef, 2, 1]);
}

#[test]
fn all_modes_and_speeds_have_consistent_totals_endpoints_and_interface_counts() {
    for functions in [
        Functions::ChargeOnly,
        Functions::Mtp(endpoints()),
        Functions::Ncm(ncm()),
        Functions::MtpNcm {
            mtp: endpoints(),
            ncm: ncm(),
        },
    ] {
        for speed in [Speed::Full, Speed::High] {
            let set = set(functions, speed);
            let mut output = [0xa5; MAX_CONFIGURATION_LENGTH + 1];
            let length = set.encode_configuration(&mut output).unwrap();
            assert_eq!(length, set.configuration_length());
            assert_eq!(
                usize::from(u16::from_le_bytes([output[2], output[3]])),
                length
            );
            assert!(output[length..].iter().all(|b| *b == 0xa5));
            let mut interfaces = [false; 3];
            let mut endpoints = [false; 256];
            let mut expected_endpoints = 0;
            let mut actual_endpoints = 0;
            for descriptor in records(&output[..length]) {
                match descriptor[1] {
                    4 => {
                        assert_eq!(actual_endpoints, expected_endpoints);
                        actual_endpoints = 0;
                        expected_endpoints = descriptor[4];
                        interfaces[usize::from(descriptor[2])] = true;
                    }
                    5 => {
                        actual_endpoints += 1;
                        let address = descriptor[2];
                        assert!(!endpoints[usize::from(address)]);
                        endpoints[usize::from(address)] = true;
                        assert_eq!(address & 0x70, 0);
                        assert_ne!(address & 0x0f, 0);
                        let packet = u16::from_le_bytes([descriptor[4], descriptor[5]]);
                        if descriptor[3] == 2 {
                            assert_eq!(packet, if speed == Speed::Full { 64 } else { 512 });
                            assert_eq!(descriptor[6], 0);
                        } else {
                            assert_eq!(descriptor[3], 3);
                            assert!(packet <= 64);
                            assert_eq!(descriptor[6], if speed == Speed::Full { 32 } else { 9 });
                        }
                    }
                    _ => {}
                }
            }
            assert_eq!(actual_endpoints, expected_endpoints);
            assert_eq!(
                interfaces.iter().filter(|i| **i).count(),
                usize::from(output[4])
            );
        }
    }
}

#[test]
fn combined_mode_renumbers_ncm_iad_union_and_interfaces() {
    let set = set(
        Functions::MtpNcm {
            mtp: endpoints(),
            ncm: ncm(),
        },
        Speed::High,
    );
    let mut output = [0; MAX_CONFIGURATION_LENGTH];
    assert_eq!(
        set.encode_configuration(&mut output).unwrap(),
        MAX_CONFIGURATION_LENGTH
    );
    let descriptors = records(&output);
    assert_eq!(descriptors[5], &[8, 11, 1, 2, 2, 0x0d, 0, 0]);
    assert_eq!(descriptors[8], &[5, 0x24, 6, 1, 2]);
    let interface_pairs: Vec<_> = descriptors
        .iter()
        .filter(|d| d[1] == 4)
        .map(|d| (d[2], d[3]))
        .collect();
    assert_eq!(interface_pairs, [(0, 0), (1, 0), (2, 0), (2, 1)]);
}

#[test]
fn other_speed_descriptors_use_the_other_speed_and_qualifier_layout() {
    for speed in [Speed::Full, Speed::High] {
        let set = set(
            Functions::MtpNcm {
                mtp: endpoints(),
                ncm: ncm(),
            },
            speed,
        );
        let mut output = [0; MAX_CONFIGURATION_LENGTH];
        let length = set.encode_other_speed_configuration(&mut output).unwrap();
        assert_eq!(output[1], 7);
        for descriptor in records(&output[..length]) {
            if descriptor[1] == 5 && descriptor[3] == 2 {
                assert_eq!(
                    u16::from_le_bytes([descriptor[4], descriptor[5]]),
                    if speed == Speed::Full { 512 } else { 64 }
                );
            }
        }
        assert_eq!(set.encode_device_qualifier(&mut output).unwrap(), 10);
        assert_eq!(&output[..10], &[10, 6, 0, 2, 0xef, 2, 1, 64, 1, 0]);
    }
}

#[test]
fn strings_encode_utf16_language_and_ncm_mac_without_terminator() {
    let mut set = set(Functions::Ncm(ncm()), Speed::High);
    let mut output = [0xa5; MAX_STRING_LENGTH];
    assert_eq!(set.encode_string(0, 0, &mut output).unwrap(), 4);
    assert_eq!(&output[..4], &[4, 3, 9, 4]);
    assert_eq!(set.encode_string(1, 0x0409, &mut output).unwrap(), 10);
    assert_eq!(&output[..10], &[10, 3, b'T', 0, b'e', 0, b's', 0, b't', 0]);
    assert_eq!(set.encode_string(4, 0x0409, &mut output).unwrap(), 26);
    let mac: Vec<_> = output[2..26]
        .chunks_exact(2)
        .map(|pair| {
            assert_eq!(pair[1], 0);
            pair[0]
        })
        .collect();
    assert_eq!(&mac, b"020012ABCDEF");
    assert!(output[26..].iter().all(|b| *b == 0xa5));
    set = DescriptorSet::new(
        Identity::new(1, 0, 0).unwrap(),
        Speed::Full,
        500,
        Functions::ChargeOnly,
        Strings {
            product: "é📷",
            manufacturer: "",
            serial: "",
            ..STRINGS
        },
    )
    .unwrap();
    assert_eq!(set.encode_string(2, 0x0409, &mut output).unwrap(), 8);
    assert_eq!(&output[..8], &[8, 3, 0xe9, 0, 0x3d, 0xd8, 0xf7, 0xdc]);
    set.encode_device(&mut output).unwrap();
    assert_eq!(&output[14..17], &[0, 2, 0]);
    assert_eq!(
        set.encode_string(1, 0x0409, &mut output),
        Err(Failure::Unsupported)
    );
    assert_eq!(
        set.encode_string(2, 0x040c, &mut output),
        Err(Failure::Unsupported)
    );
}

#[test]
fn every_short_output_is_rejected_without_mutation() {
    for functions in [
        Functions::ChargeOnly,
        Functions::Mtp(endpoints()),
        Functions::Ncm(ncm()),
        Functions::MtpNcm {
            mtp: endpoints(),
            ncm: ncm(),
        },
    ] {
        let set = set(functions, Speed::High);
        for capacity in 0..set.configuration_length() {
            let mut output = [0xa5; MAX_CONFIGURATION_LENGTH];
            assert_eq!(
                set.encode_configuration(&mut output[..capacity]),
                Err(Failure::Capacity)
            );
            assert!(output.iter().all(|b| *b == 0xa5));
            assert_eq!(
                set.encode_other_speed_configuration(&mut output[..capacity]),
                Err(Failure::Capacity)
            );
            assert!(output.iter().all(|b| *b == 0xa5));
        }
        for capacity in 0..DEVICE_LENGTH {
            let mut output = [0xa5; DEVICE_LENGTH];
            assert_eq!(
                set.encode_device(&mut output[..capacity]),
                Err(Failure::Capacity)
            );
            assert!(output.iter().all(|b| *b == 0xa5));
            if capacity < 10 {
                assert_eq!(
                    set.encode_device_qualifier(&mut output[..capacity]),
                    Err(Failure::Capacity)
                );
                assert!(output.iter().all(|b| *b == 0xa5));
            }
        }
        for (index, length) in [(0, 4), (1, 10), (2, 8), (3, 8)] {
            for capacity in 0..length {
                let mut output = [0xa5; MAX_STRING_LENGTH];
                assert_eq!(
                    set.encode_string(index, 0x0409, &mut output[..capacity]),
                    Err(Failure::Capacity)
                );
                assert!(output.iter().all(|b| *b == 0xa5));
            }
        }
    }
    let set = set(Functions::Ncm(ncm()), Speed::Full);
    for capacity in 0..26 {
        let mut output = [0xa5; 26];
        assert_eq!(
            set.encode_string(4, 0x0409, &mut output[..capacity]),
            Err(Failure::Capacity)
        );
        assert!(output.iter().all(|b| *b == 0xa5));
    }
}

#[test]
fn validation_rejects_bad_identity_endpoints_power_and_strings() {
    for vendor in [0, 0xffff] {
        assert_eq!(Identity::new(vendor, 1, 0), Err(Failure::Invalid));
    }
    for release in [0x000a, 0x00a0, 0x0a00, 0xa000] {
        assert_eq!(Identity::new(1, 1, release), Err(Failure::Invalid));
    }
    for invalid in [0, 16, 0x81, 255] {
        assert_eq!(Endpoints::new(invalid, 1, 2), Err(Failure::Invalid));
        assert_eq!(Endpoints::new(1, invalid, 2), Err(Failure::Invalid));
        assert_eq!(Endpoints::new(1, 1, invalid), Err(Failure::Invalid));
    }
    assert_eq!(Endpoints::new(1, 2, 1), Err(Failure::Invalid));
    for mac in [[0; 6], [1, 0, 0, 0, 0, 0], [255; 6]] {
        assert_eq!(Ncm::new(endpoints(), mac, 1514), Err(Failure::Invalid));
    }
    assert_eq!(
        Ncm::new(endpoints(), [2, 0, 0, 0, 0, 1], 1513),
        Err(Failure::Invalid)
    );
    let identity = Identity::new(1, 1, 0).unwrap();
    for power in [0, 501, u16::MAX] {
        assert!(matches!(
            DescriptorSet::new(identity, Speed::Full, power, Functions::ChargeOnly, STRINGS),
            Err(Failure::Invalid)
        ));
    }
    for language_id in [0, 0xffff] {
        assert!(matches!(
            DescriptorSet::new(
                identity,
                Speed::Full,
                100,
                Functions::ChargeOnly,
                Strings {
                    language_id,
                    ..STRINGS
                }
            ),
            Err(Failure::Invalid)
        ));
    }
    for product in [
        "a\0b".to_string(),
        "a\nb".to_string(),
        "x".repeat(127),
        "📷".repeat(64),
        "界".repeat(127),
    ] {
        assert!(matches!(
            DescriptorSet::new(
                identity,
                Speed::Full,
                100,
                Functions::ChargeOnly,
                Strings {
                    product: &product,
                    ..STRINGS
                }
            ),
            Err(Failure::Invalid)
        ));
    }
    let longest = "界".repeat(126);
    let set = DescriptorSet::new(
        identity,
        Speed::Full,
        500,
        Functions::ChargeOnly,
        Strings {
            product: &longest,
            ..STRINGS
        },
    )
    .unwrap();
    let mut output = [0; MAX_STRING_LENGTH];
    assert_eq!(
        set.encode_string(2, 0x0409, &mut output).unwrap(),
        MAX_STRING_LENGTH
    );
    assert_eq!(output[0], 254);
    assert!(core::mem::size_of::<DescriptorSet<'_>>() <= 128);
}

#[test]
fn combined_functions_reject_every_same_direction_collision() {
    for ncm_endpoints in [
        Endpoints::new(1, 3, 4).unwrap(),
        Endpoints::new(3, 1, 4).unwrap(),
        Endpoints::new(3, 3, 2).unwrap(),
        Endpoints::new(2, 3, 4).unwrap(),
        Endpoints::new(3, 3, 1).unwrap(),
    ] {
        let ncm = Ncm::new(ncm_endpoints, [2, 0, 0, 0, 0, 1], 1514).unwrap();
        assert!(matches!(
            DescriptorSet::new(
                Identity::new(1, 1, 0).unwrap(),
                Speed::Full,
                100,
                Functions::MtpNcm {
                    mtp: endpoints(),
                    ncm
                },
                STRINGS
            ),
            Err(Failure::Invalid)
        ));
    }
    // A number in the opposite direction remains a distinct endpoint address.
    let ncm = Ncm::new(Endpoints::new(3, 2, 4).unwrap(), [2, 0, 0, 0, 0, 1], 1514).unwrap();
    let _ = set(
        Functions::MtpNcm {
            mtp: endpoints(),
            ncm,
        },
        Speed::Full,
    );
}
