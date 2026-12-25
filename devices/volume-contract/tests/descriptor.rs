use ogen_device_volume::{Descriptor, Error, Partition};
fn partition() -> Partition {
    Partition {
        index: 34,
        first: 16_515_072,
        sectors: 44_523_487,
        guid: [0x43; 16],
    }
}
fn descriptor() -> Descriptor {
    Descriptor::new(61_071_360, partition(), [0xa5; 16]).unwrap()
}
#[test]
fn descriptor_roundtrips_and_preserves_anchor_and_data_bounds() {
    let d = descriptor();
    let bytes = d.encode();
    assert_eq!(Descriptor::parse(&bytes), Ok(d));
    assert_eq!(d.data().first, 16_515_080);
    assert_eq!(d.data().sectors, 44_523_472);
    assert!(d.data().first + d.data().sectors <= partition().first + partition().sectors);
    for sector in 0..8 {
        d.verify_anchor_sector(sector, &d.anchor_sector(sector).unwrap())
            .unwrap();
    }
    let mut other = d.anchor_sector(7).unwrap();
    other[511] = 1;
    assert_eq!(d.verify_anchor_sector(7, &other), Err(Error::Identity));
    assert_eq!(d.anchor_sector(8), Err(Error::Bounds));
}
#[test]
fn foreign_capacity_guid_range_index_and_installation_are_rejected() {
    let d = descriptor();
    assert_eq!(d.bind(61_071_359, partition()), Err(Error::Identity));
    for field in 0..4 {
        let mut p = partition();
        match field {
            0 => p.guid[0] ^= 1,
            1 => p.first += 8,
            2 => p.sectors -= 8,
            _ => p.index -= 1,
        };
        assert_eq!(d.bind(61_071_360, p), Err(Error::Identity));
    }
    for p in [
        Partition {
            first: u64::MAX - 7,
            ..partition()
        },
        Partition {
            sectors: u64::MAX,
            ..partition()
        },
        Partition {
            first: 0,
            ..partition()
        },
        Partition {
            sectors: 2055,
            ..partition()
        },
        Partition {
            index: 0,
            ..partition()
        },
        Partition {
            guid: [0; 16],
            ..partition()
        },
    ] {
        assert!(Descriptor::new(61_071_360, p, [0xa5; 16]).is_err());
    }
    assert!(Descriptor::new(61_071_360, partition(), [0; 16]).is_err());
    let other = Descriptor::new(61_071_360, partition(), [0xa6; 16]).unwrap();
    assert_eq!(
        d.verify_anchor_sector(0, &other.anchor_sector(0).unwrap()),
        Err(Error::Identity)
    );
}
#[test]
fn damaged_and_rehashed_noncanonical_packets_never_authorize_a_range() {
    let d = descriptor();
    let mut bytes = d.encode();
    bytes[80] ^= 1;
    assert_eq!(Descriptor::parse(&bytes), Err(Error::Integrity));
    for at in [40, 48] {
        let mut bytes = d.encode();
        bytes[at] ^= 1;
        let sum = gen_crypto::digest(&bytes[..96]);
        bytes[96..].copy_from_slice(&sum);
        assert_eq!(Descriptor::parse(&bytes), Err(Error::Bounds));
    }
    for length in [0, 127] {
        assert_eq!(Descriptor::parse(&d.encode()[..length]), Err(Error::Format));
    }
}
