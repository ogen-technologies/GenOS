use ogen_device_lab_agent::{
    storage::Crc32,
    storage_volume::{Error, VolumePlan},
};
fn plan() -> [u8; 132] {
    let mut p = [0; 132];
    p[..8].copy_from_slice(b"OGVOLP01");
    for (at, v) in [
        (8, 61_071_360u64),
        (16, 15_630_336),
        (24, 884_736),
        (32, 15_908_864),
    ] {
        p[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }
    for (at, v) in [
        (40, 2048u32),
        (44, 8),
        (48, 1),
        (52, 0xce949110),
        (56, 512),
        (60, 33),
    ] {
        p[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    p[64..80].fill(1);
    p[80..96].fill(2);
    p[96..128].fill(3);
    seal(&mut p);
    p
}
fn seal(p: &mut [u8; 132]) {
    let crc = Crc32::digest(&p[..128]);
    p[128..].copy_from_slice(&crc.to_le_bytes());
}
#[test]
fn guarded_plan_is_bounded_versioned_and_integrity_checked() {
    let raw = plan();
    let p = VolumePlan::parse(&raw).unwrap();
    assert_eq!(p.first_lba(), 15_908_872);
    assert_eq!(p.capacity(), 61_071_360);
    for length in [0, 8, 104, 131] {
        assert!(matches!(
            VolumePlan::parse(&raw[..length]),
            Err(Error::Format)
        ));
    }
    let mut corrupt = raw;
    corrupt[96] ^= 1;
    assert!(matches!(VolumePlan::parse(&corrupt), Err(Error::Format)));
    for at in [40, 44, 48, 56, 60, 64, 80, 96] {
        let mut bad = raw;
        let length = if at >= 96 {
            32
        } else if at >= 64 {
            16
        } else {
            4
        };
        bad[at..at + length].fill(0);
        seal(&mut bad);
        assert!(VolumePlan::parse(&bad).is_err(), "at={at}");
    }
}
#[test]
fn file_or_partition_overflow_and_guardless_extents_never_parse() {
    for (at, value) in [
        (16, u64::MAX),
        (24, u64::MAX),
        (32, u64::MAX),
        (32, 15_630_336),
        (32, 16_515_064),
    ] {
        let mut bad = plan();
        bad[at..at + 8].copy_from_slice(&value.to_le_bytes());
        seal(&mut bad);
        assert!(matches!(VolumePlan::parse(&bad), Err(Error::Bounds)));
    }
}
