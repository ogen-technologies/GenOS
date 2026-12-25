use ogen_device_lab_agent::{
    storage::{Crc32, Header},
    storage_fixture::{Error, Fixture},
};

fn seal(raw: &mut [u8; 104]) {
    let crc = Crc32::digest(&raw[..100]);
    raw[100..].copy_from_slice(&crc.to_le_bytes());
}
fn wire() -> [u8; 104] {
    let mut raw = [0; 104];
    raw[..8].copy_from_slice(b"OGFIXP01");
    for (at, value) in [
        (8, 61_071_360u64),
        (16, 15_630_336),
        (24, 884_736),
        (32, 15_904_768),
    ] {
        raw[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    for (at, value) in [(40, 32u32), (44, 8), (48, 1), (52, 0xce949110), (96, 33)] {
        raw[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    raw[64..80].fill(0x42);
    raw[80..96].fill(0xa5);
    for second in [false, true] {
        let bytes: [u8; 512] = core::array::from_fn(|i| {
            let at = 4096 + usize::from(second) * 512 + i;
            0x42 ^ at as u8 ^ (at >> 5) as u8 ^ 0x5a
        });
        let at = 56 + usize::from(second) * 4;
        raw[at..at + 4].copy_from_slice(&Crc32::digest(&bytes).to_le_bytes());
    }
    seal(&mut raw);
    raw
}
fn header(crc: u32) -> Header {
    let mut raw = [0u8; 512];
    raw[..8].copy_from_slice(b"EFI PART");
    for (at, value) in [(8, 0x10000u32), (12, 92), (80, 128), (84, 128), (88, crc)] {
        raw[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    for (at, value) in [
        (24, 1u64),
        (32, 61_071_359),
        (40, 34),
        (48, 61_071_326),
        (72, 2),
    ] {
        raw[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    raw[56..72].fill(1);
    let checksum = Crc32::digest(&raw[..92]);
    raw[16..20].copy_from_slice(&checksum.to_le_bytes());
    Header::parse(&raw, 61_071_360, 1).unwrap()
}

#[test]
fn immutable_file_plan_binds_two_exact_sectors_and_independent_preimages() {
    let f = Fixture::parse(&wire()).unwrap();
    assert_eq!(
        (f.capacity(), f.rca(), f.first_write(), f.second_write()),
        (61_071_360, 1, 15_904_776, 15_904_777)
    );
    assert_ne!(f.initial_sector(false), f.initial_sector(true));
    for second in [false, true] {
        let expected = f.initial_sector(second);
        f.check_preimage(second, &expected).unwrap();
        let mut wrong = expected;
        wrong[511] ^= 1;
        assert_eq!(f.check_preimage(second, &wrong), Err(Error::Preimage));
    }
}

#[test]
fn short_changed_and_overflowing_plans_never_establish_a_scope() {
    let raw = wire();
    assert!(Fixture::parse(&raw[..103]).is_err());
    let mut extended = raw.to_vec();
    extended.push(0);
    assert!(Fixture::parse(&extended).is_err());
    for (at, value) in [
        (8, u64::MAX),
        (16, u64::MAX - 7),
        (24, u64::MAX),
        (32, 15_630_336),
        (32, 15_630_337),
        (32, 16_515_064),
    ] {
        let mut changed = raw;
        changed[at..at + 8].copy_from_slice(&value.to_le_bytes());
        seal(&mut changed);
        assert!(Fixture::parse(&changed).is_err());
    }
    for (at, value) in [
        (40, 33u32),
        (44, 0),
        (48, 0),
        (48, 65536),
        (96, 0),
        (96, 129),
    ] {
        let mut changed = raw;
        changed[at..at + 4].copy_from_slice(&value.to_le_bytes());
        seal(&mut changed);
        assert!(Fixture::parse(&changed).is_err());
    }
    let mut wrong = raw;
    wrong[64] ^= 1;
    assert!(Fixture::parse(&wrong).is_err());
    seal(&mut wrong);
    assert!(Fixture::parse(&wrong).is_err());
}

#[test]
fn verified_gpt_header_and_exact_partition_identity_are_both_required() {
    let f = Fixture::parse(&wire()).unwrap();
    let h = header(0xce949110);
    assert_eq!(f.entry_sector(h).unwrap(), 10);
    let mut block = [0; 512];
    block[..16].fill(3);
    block[16..32].fill(0xa5);
    block[32..40].copy_from_slice(&15_630_336u64.to_le_bytes());
    block[40..48].copy_from_slice(&16_515_071u64.to_le_bytes());
    f.check_entry(h, &block).unwrap();
    assert_eq!(f.entry_sector(header(0xce949111)), Err(Error::Binding));
    for at in [0, 16, 32, 40] {
        let mut wrong = block;
        if at == 0 {
            wrong[..16].fill(0);
        } else {
            wrong[at] ^= 1;
        }
        assert_eq!(f.check_entry(h, &wrong), Err(Error::Binding));
    }
}
