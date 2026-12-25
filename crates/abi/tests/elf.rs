use gen_abi::*;

fn set(data: &mut [u8], offset: usize, n: u64, size: usize) {
    data[offset..offset + size].copy_from_slice(&n.to_le_bytes()[..size]);
}
fn valid() -> Vec<u8> {
    let mut d = vec![0; 0x3000];
    d[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    for (at, n, size) in [
        (16, 2, 2),
        (18, 183, 2),
        (20, 1, 4),
        (24, IMAGE_BASE as u64, 8),
        (32, 64, 8),
        (52, 64, 2),
        (54, 56, 2),
        (56, 2, 2),
    ] {
        set(&mut d, at, n, size);
    }
    for (i, flags) in [5, 6].into_iter().enumerate() {
        let p = 64 + i * 56;
        for (at, n, size) in [
            (0, 1, 4),
            (4, flags, 4),
            (8, ((i + 1) * 4096) as u64, 8),
            (16, (IMAGE_BASE + i * 4096) as u64, 8),
            (24, (IMAGE_BASE + i * 4096) as u64, 8),
            (32, 4096, 8),
            (40, 4096, 8),
            (48, 4096, 8),
        ] {
            set(&mut d, p + at, n, size);
        }
    }
    d
}
#[test]
fn complete_page_ranges_are_validated() {
    let image = Image::parse(&valid()).unwrap();
    assert!(image.permits(IMAGE_BASE, 8192, false));
    assert!(!image.permits(IMAGE_BASE + 4095, 2, true));
    assert!(image.permits(IMAGE_BASE + 4096, 4096, true));
    assert!(!image.permits(IMAGE_BASE + 8191, 2, false));
    assert!(image.permits(STACK_BASE, STACK_SIZE, true));
    for (at, len) in [
        (STACK_BASE - 1, 2),
        (STACK_TOP - 1, 2),
        (usize::MAX, 2),
        (0x40200000, 4),
        (IMAGE_BASE, 0),
    ] {
        assert!(!image.permits(at, len, false));
    }
}
#[test]
fn rejects_every_truncated_header() {
    let data = valid();
    for size in 0..176 {
        assert!(Image::parse(&data[..size]).is_err());
    }
}
#[test]
fn rejects_malformed_or_dangerous_segments() {
    for (at, n, size) in [
        (64, 2, 4),
        (68, 7, 4),
        (72, u64::MAX, 8),
        (80, 0x40200000, 8),
        (96, 8192, 8),
        (104, u64::MAX, 8),
        (112, 1, 8),
        (32, u64::MAX, 8),
        (56, 65535, 2),
        (24, (IMAGE_BASE + 4096) as u64, 8),
        (24, (IMAGE_BASE + 1) as u64, 8),
    ] {
        let mut data = valid();
        set(&mut data, at, n, size);
        assert!(Image::parse(&data).is_err(), "accepted field {at}");
    }
}
#[test]
fn rejects_page_overlap_even_with_different_byte_ranges() {
    let mut data = valid();
    set(&mut data, 120 + 16, IMAGE_BASE as u64, 8);
    set(&mut data, 120 + 24, IMAGE_BASE as u64, 8);
    assert_eq!(Image::parse(&data).unwrap_err(), ElfError::Overlap);
}

#[test]
fn executable_machine_is_explicit_and_x86_entry_does_not_inherit_arm_alignment() {
    let mut elf = valid();
    assert!(Image::parse_for(&elf, Architecture::X86_64).is_err());
    set(&mut elf, 18, 62, 2);
    set(&mut elf, 24, (IMAGE_BASE + 1) as u64, 8);
    assert!(Image::parse_for(&elf, Architecture::X86_64).is_ok());
    assert!(Image::parse_for(&elf, Architecture::Aarch64).is_err());
    assert!(Image::parse(&elf).is_err());
    set(&mut elf, 68, 7, 4);
    assert!(Image::parse_for(&elf, Architecture::X86_64).is_err());
}
