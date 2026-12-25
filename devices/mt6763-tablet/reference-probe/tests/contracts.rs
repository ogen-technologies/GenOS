use ogen_t40_reference_probe::{
    ALLOW, AUDIT_ARCH_AARCH64, BLOCK_SIZE_IOCTL, Filter, KILL, READ_FLAGS, number,
};

// Independent cBPF interpreter over Linux seccomp_data; no syscall is performed.
fn decide(f: &Filter, arch: u32, nr: u32, args: [u64; 6]) -> u32 {
    let mut data = [0u32; 16];
    data[0] = nr;
    data[1] = arch;
    for (i, arg) in args.into_iter().enumerate() {
        data[4 + 2 * i] = arg as u32;
        data[5 + 2 * i] = (arg >> 32) as u32;
    }
    let (mut pc, mut accumulator) = (0usize, 0u32);
    for _ in 0..256 {
        let i = f.instructions()[pc];
        pc += 1;
        match i.code {
            0x20 => {
                assert!(i.value.is_multiple_of(4));
                accumulator = data[i.value as usize / 4];
            }
            0x15 => pc += usize::from(if accumulator == i.value { i.yes } else { i.no }),
            0x06 => return i.value,
            _ => panic!("unsupported filter instruction"),
        }
    }
    panic!("unbounded filter")
}

#[test]
fn log_reader_never_consumes_clears_or_configures() {
    let f = Filter::charger_log(4).unwrap();
    let baseline = Filter::new(4).unwrap();
    for action in 0..16 {
        for bytes in [0, 65535, 65536, 65537, (1 << 32) + 65536] {
            let args = [action, 0x500000, bytes, 0, 0, 0];
            assert_eq!(
                decide(&f, AUDIT_ARCH_AARCH64, 116, args),
                if action == 3 && bytes == 65536 {
                    ALLOW
                } else {
                    KILL
                }
            );
            assert_eq!(decide(&baseline, AUDIT_ARCH_AARCH64, 116, args), KILL);
        }
    }
    assert_eq!(
        decide(
            &f,
            AUDIT_ARCH_AARCH64,
            116,
            [(1 << 32) + 3, 0, 65536, 0, 0, 0]
        ),
        KILL
    );
    assert_eq!(
        decide(&f, AUDIT_ARCH_AARCH64, 56, [0, 0, 0xa0002, 0, 0, 0]),
        KILL
    );
    assert_eq!(decide(&f, AUDIT_ARCH_AARCH64, 64, [0, 0, 1, 0, 0, 0]), KILL);
}

#[test]
fn charger_authority_only_selects_read_registers_and_pins_its_descriptor() {
    use ogen_t40_reference_probe::SELECTOR_FLAGS;
    let (path, tokens) = (0x401000, 0x402000);
    for opening in [false, true] {
        let f = Filter::charger(4, path, tokens, opening).unwrap();
        assert!(f.instructions().len() <= 200);
        for nr in 0..512 {
            let allowed =
                matches!(nr, 63 | 93 | 94 | 101 | 113 | 62) || opening && matches!(nr, 57 | 44);
            assert_eq!(
                decide(&f, AUDIT_ARCH_AARCH64, nr, [0; 6]),
                if allowed { ALLOW } else { KILL },
                "{nr}, {opening}"
            );
        }
        for fd in [0, 1, 4, 5, 0x1_0000_0000] {
            for pointer in [
                tokens - 1,
                tokens,
                tokens + 4,
                tokens + 5,
                tokens + (1 << 32),
            ] {
                for length in [0, 1, 2, 4, (1 << 32) + 1] {
                    let allowed = fd == 4
                        || fd == 0 && length == 1 && (tokens..tokens + 5).contains(&pointer);
                    assert_eq!(
                        decide(&f, AUDIT_ARCH_AARCH64, 64, [fd, pointer, length, 0, 0, 0]),
                        if allowed { ALLOW } else { KILL }
                    );
                }
            }
        }
        for ptr in [path, path + 1, path + (1 << 32)] {
            for flags in [
                SELECTOR_FLAGS,
                SELECTOR_FLAGS | 0x40,
                SELECTOR_FLAGS | 0x200,
            ] {
                let allowed = opening && ptr == path && flags == SELECTOR_FLAGS;
                assert_eq!(
                    decide(
                        &f,
                        AUDIT_ARCH_AARCH64,
                        56,
                        [(-100i64) as u64, ptr, u64::from(flags), 0, 0, 0]
                    ),
                    if allowed { ALLOW } else { KILL }
                );
            }
        }
        assert_eq!(
            decide(&f, AUDIT_ARCH_AARCH64, 277, [1, 0, 0, 0, 0, 0]),
            if opening { ALLOW } else { KILL }
        );
        for fd in [1, 5, 63] {
            assert_eq!(
                decide(&f, AUDIT_ARCH_AARCH64, 57, [fd, 0, 0, 0, 0, 0]),
                ALLOW
            );
        }
        assert_eq!(
            decide(&f, AUDIT_ARCH_AARCH64, 57, [1 << 32, 0, 0, 0, 0, 0]),
            if opening { ALLOW } else { KILL }
        );
        assert_eq!(decide(&f, AUDIT_ARCH_AARCH64, 62, [1, 0, 0, 0, 0, 0]), KILL);
        assert_eq!(decide(&f, AUDIT_ARCH_AARCH64, 62, [0, 1, 0, 0, 0, 0]), KILL);
        assert_eq!(decide(&f, 0x40000028, 64, [4, 0, 1, 0, 0, 0]), KILL);
    }
    assert!(Filter::charger(4, path, u64::MAX, true).is_none());
}

#[test]
fn filter_cannot_flash_reboot_exec_mount_or_disable_the_timer() {
    let f = Filter::new(4).unwrap();
    for nr in 0..512 {
        let mut args = [0; 6];
        let allowed = matches!(nr, 57 | 63 | 93 | 94 | 101 | 113);
        assert_eq!(
            decide(&f, AUDIT_ARCH_AARCH64, nr, args),
            if allowed { ALLOW } else { KILL },
            "{nr}"
        );
        args[0] = 4;
        args[2] = u64::from(READ_FLAGS);
        assert_eq!(decide(&f, 0x40000028, nr, args), KILL);
    }
    assert!(Filter::new(2).is_none());
    assert!(Filter::new(64).is_none());
}

#[test]
fn only_pipe_output_read_only_opens_and_size_queries_are_allowed() {
    let f = Filter::new(4).unwrap();
    for fd in 0..1024 {
        let args = [fd, 0, 4096, 0, 0, 0];
        assert_eq!(
            decide(&f, AUDIT_ARCH_AARCH64, 64, args),
            if fd == 4 { ALLOW } else { KILL }
        );
    }
    assert_eq!(
        decide(&f, AUDIT_ARCH_AARCH64, 64, [4 + (1 << 32), 0, 1, 0, 0, 0]),
        KILL
    );
    for flags in [
        READ_FLAGS,
        READ_FLAGS | 1,
        READ_FLAGS | 2,
        READ_FLAGS | 0x40,
        READ_FLAGS | 0x200,
        READ_FLAGS | 0x400,
    ] {
        assert_eq!(
            decide(
                &f,
                AUDIT_ARCH_AARCH64,
                56,
                [u64::MAX, 0, u64::from(flags), 0, 0, 0]
            ),
            if flags == READ_FLAGS { ALLOW } else { KILL }
        );
    }
    assert_eq!(
        decide(
            &f,
            AUDIT_ARCH_AARCH64,
            56,
            [0, 0, u64::from(READ_FLAGS) + (1 << 32), 0, 0, 0]
        ),
        KILL
    );
    assert_eq!(
        decide(
            &f,
            AUDIT_ARCH_AARCH64,
            29,
            [0, u64::from(BLOCK_SIZE_IOCTL), 0, 0, 0, 0]
        ),
        ALLOW
    );
    for request in [
        0x1261,
        0x1262,
        0x1277,
        u64::from(BLOCK_SIZE_IOCTL) + (1 << 32),
    ] {
        assert_eq!(
            decide(&f, AUDIT_ARCH_AARCH64, 29, [0, request, 0, 0, 0, 0]),
            KILL
        );
    }
}

#[test]
fn raw_samples_are_strict_bounded_numbers_not_recovery_commands() {
    assert_eq!(number(b" 3763000\n"), Some(3763000));
    assert_eq!(number(b"-150000\n"), Some(-150000));
    for raw in [
        &b""[..],
        b"-",
        b"1\nwipe_cache",
        b"+42",
        b"1 2",
        b"9223372036854775808",
        b"nan",
    ] {
        assert_eq!(number(raw), None);
    }
}
