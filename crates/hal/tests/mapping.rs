use gen_hal::{
    MemoryMap, Region,
    mapping::{BLOCK, PAGE, Uniform},
};

#[test]
fn exact_framebuffer_edges_never_round_into_adjacent_firmware() {
    let owner = Region::new(0x7f140000, 0xdb0000);
    let chunks: Vec<_> = Uniform::new(owner).unwrap().collect();
    assert_eq!(chunks.first().unwrap().start, owner.start);
    assert_eq!(
        chunks.last().unwrap().start + chunks.last().unwrap().bytes,
        0x7fef0000
    );
    let mut cursor = owner.start;
    for chunk in &chunks {
        assert_eq!(chunk.start, cursor);
        assert!(owner.contains(Region::new(chunk.start, chunk.bytes)));
        cursor += chunk.bytes;
    }
    assert_eq!(chunks.iter().filter(|c| c.bytes == BLOCK).count(), 6);
    assert_eq!(cursor, owner.end().unwrap());
}

#[test]
fn aligned_platforms_keep_only_large_blocks_and_need_no_extra_tables() {
    const MAP: MemoryMap = MemoryMap {
        ram: Region::new(0x40000000, 0x10000000),
        kernel: Region::new(0x40200000, 0x2000000),
        dma: Region::new(0x48000000, 0x4000000),
        auxiliary_dma: &[Region::new(0x4c000000, 0x1000000)],
        devices: &[
            Region::new(0x8000000, 0x200000),
            Region::new(0x9000000, 0x200000),
        ],
    };
    let map = MAP;
    assert!(map.validate(Region::new(0x50000000, 0x200000)).is_ok());
    assert_eq!(map.fine_tables_required(), Ok(0));
    assert!(Uniform::new(map.dma).unwrap().all(|c| c.bytes == BLOCK));
}

#[test]
fn partial_windows_share_one_table_without_exposing_the_gap() {
    const MAP: MemoryMap = MemoryMap {
        ram: Region::new(0x40000000, 0xc0000000),
        kernel: Region::new(0x40200000, 0x2000000),
        dma: Region::new(0x7f140000, 0xdb0000),
        auxiliary_dma: &[Region::new(0x5449f000, 0x40000)],
        devices: &[
            Region::new(0xc000000, 0x40000),
            Region::new(0xc100000, 0x20000),
            Region::new(0x10007000, 0x1000),
            Region::new(0x11002000, 0x1000),
        ],
    };
    let map = MAP;
    assert!(map.validate(Region::new(0x50000000, 0x200000)).is_ok());
    assert_eq!(map.fine_tables_required(), Ok(6));
}

#[test]
fn malformed_edges_overflow_and_last_page_are_handled_exactly() {
    for region in [
        Region::new(1, PAGE),
        Region::new(0, 0),
        Region::new(0x1000, 1),
        Region::new(usize::MAX, PAGE),
        Region::new(0xfffff000, 0x2000),
    ] {
        assert!(Uniform::new(region).is_err());
    }
    let chunks: Vec<_> = Uniform::new(Region::new(0xfffff000, PAGE))
        .unwrap()
        .collect();
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].bytes, PAGE);
}
