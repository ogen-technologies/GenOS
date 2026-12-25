//! Independent four-level page walker and framebuffer writeback model.
//! Decodes emitted descriptors; it does not call the production pixel oracle.
pub fn physical(dma: &[u64], tables: &[u64], va: u64) -> Option<u64> {
    if va >> 48 != 0 {
        return None;
    }
    let mut table = 0x48011000;
    for shift in [39, 30, 21, 12] {
        let at = table + ((va >> shift) & 511) * 8;
        let value = if (0x48010000..0x48018000).contains(&at) {
            *dma.get(((at - 0x48010000) / 8) as usize)?
        } else if (0x48018000..0x48020000).contains(&at) {
            *tables.get(((at - 0x48018000) / 8) as usize)?
        } else {
            return None;
        };
        if shift == 12 {
            if value & 3 != 1 || value & 192 != 192 || value & (1 << 54) == 0 {
                return None;
            }
            return Some((value & 0x000000fffffff000) | (va & 4095));
        }
        if value & 3 != 3 {
            return None;
        }
        table = value & 0x000000fffffff000;
    }
    None
}

pub fn execute(dma: &mut [u64], tables: &mut [u64], pixels: &mut [u64], head: u64, defect: u8) {
    let cmd = |va| ((physical(dma, tables, va).unwrap() - 0x48010000) / 8) as usize;
    let at = cmd(head);
    let kind = (dma[at + 2] >> 1) & 127;
    assert!(matches!(kind, 1 | 9));
    assert_eq!(dma[at + 3], 0);
    if kind == 9 {
        let fb = cmd(dma[at + 5] & !63);
        let width = (dma[fb + 4] & 0xffff) + 1;
        let height = (dma[fb + 4] >> 16 & 0xffff) + 1;
        assert_eq!((width, height), (800, 640));
        assert_eq!(dma[fb + 21], 3200);
        assert_eq!(dma[fb + 7], 0); // No tiler job in this public mapping trial.
        let swizzle = (dma[fb + 16] >> 48) & 0xfff;
        assert_eq!(swizzle, 0x60a);
        let color = dma[fb + 22] as u32;
        let mut packed = 0u32;
        for channel in 0..4 {
            let source = if defect == 2 {
                channel
            } else {
                (swizzle >> (channel * 3)) & 7
            };
            packed |= ((color >> (source * 8)) & 255) << (channel * 8);
        }
        let target = dma[fb + 20];
        for y in 0..height {
            for x in (0..width).step_by(2) {
                let va = target + y * dma[fb + 21] + x * 4;
                let pa = physical(dma, tables, va).unwrap();
                let base = if pixels.len() == 3 * 512000 {
                    0x7f140000
                } else {
                    0x7f910000
                };
                assert!((base..base + pixels.len() as u64 * 8).contains(&pa));
                assert_eq!(physical(dma, tables, va + 7), Some(pa + 7));
                let index = ((pa - base) / 8) as usize;
                if (defect == 1 && x == 0 && y == 0) || (defect == 3 && x == 798 && y == 639) {
                    continue;
                }
                pixels[index] = u64::from(packed) | (u64::from(packed) << 32);
            }
        }
    }
    if defect != 7 {
        dma[at] = 1;
    }
    if head == 0x100080 {
        match defect {
            4 => tables[2047] ^= 1,
            5 => tables[1512] = 0x7fcf8000 | 0xcd | (1 << 54),
            6 => pixels[pixels.len() / 2 + 57] ^= 1,
            8 => dma[at + 7] ^= 1,
            9 => dma[3 * 512 + 3] ^= 0x1000,
            _ => {}
        }
    }
}
