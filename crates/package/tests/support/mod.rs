use gen_abi::*;

fn set(data: &mut [u8], offset: usize, n: u64, size: usize) {
    data[offset..offset + size].copy_from_slice(&n.to_le_bytes()[..size]);
}
pub fn valid() -> Vec<u8> {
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
