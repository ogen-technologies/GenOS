use gen_hal::{MappingLimits, MemoryMap, Region};
const MIB: usize = 1024 * 1024;
const USER: Region = Region::new(0x50000000, 0x24000);
const NATIVE: MappingLimits = MappingLimits {
    kernel_bytes: 64 * MIB,
    physical_end: 1u64 << 47,
    kernel_alignment: 4096,
};
fn map() -> MemoryMap {
    MemoryMap {
        ram: Region::new(0, 512 * MIB),
        kernel: Region::new(32 * MIB, 64 * MIB),
        dma: Region::new(128 * MIB, 16 * MIB),
        auxiliary_dma: &[],
        devices: &const { [Region::new(0x1_0000_0000, 4096)] },
    }
}
#[test]
fn mapper_capacity_is_explicit_and_legacy_arm_limits_do_not_change() {
    let m = map();
    assert!(m.validate(USER).is_err());
    assert_eq!(m.validate_with(USER, NATIVE), Ok(()));
    assert!(
        m.validate_with(
            USER,
            MappingLimits {
                kernel_bytes: 32 * MIB,
                ..NATIVE
            }
        )
        .is_err()
    );
}
#[test]
fn wider_addresses_do_not_disable_ownership_alignment_or_user_exclusion() {
    let mut m = map();
    m.devices = &const { [Region::new(0x1_0000_0001, 4096)] };
    assert!(m.validate_with(USER, NATIVE).is_err());
    m.devices = &[USER];
    assert!(m.validate_with(USER, NATIVE).is_err());
    m.devices = &const { [Region::new(40 * MIB, 4096)] };
    assert!(m.validate_with(USER, NATIVE).is_err());
    m.devices = &[];
    m.dma = m.kernel;
    assert!(m.validate_with(USER, NATIVE).is_err());
}
#[test]
fn malformed_capacity_or_range_overflow_fails_before_mapping() {
    for limits in [
        MappingLimits {
            kernel_bytes: 0,
            ..NATIVE
        },
        MappingLimits {
            kernel_alignment: 3,
            ..NATIVE
        },
        MappingLimits {
            physical_end: 1,
            ..NATIVE
        },
    ] {
        assert!(map().validate_with(USER, limits).is_err());
    }
    let mut m = map();
    m.devices = &const { [Region::new(usize::MAX - 4095, 8192)] };
    assert!(m.validate_with(USER, NATIVE).is_err());
}
