use ogen_t40_port::interrupts::line::Line;

#[test]
fn dtb_lines_select_exact_banks_without_widening_the_gpu_transport() {
    for (line, id, address, group, config) in [
        (Line::Control, 290, 0x0c530690, 0xa4, 0xc48),
        (Line::Mmu, 291, 0x0c530690, 0xa4, 0xc48),
        (Line::Job, 292, 0x0c530690, 0xa4, 0xc48),
        (Line::Ovl0, 246, 0x0c530638, 0x9c, 0xc3c),
    ] {
        assert_eq!(line.intid(), id);
        assert_eq!(line.polarity_address(), address);
        assert_eq!(line.word_offset(0x80), group);
        assert_eq!(line.configuration(), config);
        for offset in 0..0x10000 {
            let read = [
                0,
                4,
                0xffe8,
                group,
                group + 0x80,
                group + 0x180,
                group + 0x280,
                config,
            ]
            .contains(&offset);
            assert_eq!(line.readable(offset), read);
            let one_bit = [group + 0x80, group + 0x100, group + 0x200].contains(&offset);
            assert_eq!(
                line.writable(offset, line.bit(), line.bit()),
                one_bit || offset == config
            );
            if offset != config {
                for value in [0, u32::MAX, line.bit() | 1, 1] {
                    assert!(!line.writable(offset, value, 0));
                }
            }
        }
        for initial in [0, u32::MAX, 0xa5a5a5a5] {
            for bit in 0..32 {
                assert_eq!(
                    line.writable(config, initial ^ (1 << bit), initial),
                    line.configuration_mask() & (1 << bit) != 0
                );
            }
        }
    }
}
