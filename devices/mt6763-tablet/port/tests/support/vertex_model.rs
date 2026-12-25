//! Host descriptor/semantic model, not an emulator of Bifrost instructions.
use super::{dma_image, translate};

fn u32_at(words: &[u64], at: usize) -> u32 {
    (words[at / 8] >> ((at % 8) * 8)) as u32
}
fn f32_at(words: &[u64], at: usize) -> f32 {
    f32::from_bits(u32_at(words, at))
}
fn store(words: &mut [u64], at: usize, v: f32) {
    let shift = (at % 8) * 8;
    words[at / 8] = (words[at / 8] & !(0xffffffff << shift)) | (u64::from(v.to_bits()) << shift);
}
pub fn execute(words: &mut [u64], code: &[u64], head: u64, defect: u8) {
    let at = translate(words, head, true).unwrap();
    assert_eq!((words[at + 2] >> 1) & 127, 5);
    assert_eq!(words[at + 3], 0);
    let count = ((words[at + 4] & 0xffffffff) + 1) as usize;
    assert!(matches!(count, 4 | 8));
    assert_eq!(words[at + 5], 5 << 26);
    let d = at + 8;
    let rsd = translate(words, words[d + 7], false).unwrap();
    assert_eq!(words[rsd], 0x103000);
    assert_eq!(words[rsd + 1], 0x0009000800000000);
    assert_eq!(words[rsd + 2], 2);
    assert_eq!(words[rsd + 6], 0x6000);
    assert_eq!(words[4 * 512 + 259], 0x4802104d);
    assert_eq!(words[4 * 512 + 257], (1 << 54) | 0x4802204d);
    assert_eq!(words[4 * 512 + 260], 2);
    let ub = translate(words, words[d + 3], false).unwrap();
    let const_at = ((words[ub] >> 12) * 16 - 0x101000) as usize + 8192;
    let sys_at = ((words[ub + 1] >> 12) * 16 - 0x101000) as usize + 8192;
    let ab = translate(words, words[d + 8], false).unwrap();
    let attrs = translate(words, words[d + 9], false).unwrap();
    let vb = translate(words, words[d + 10], false).unwrap();
    let varying = translate(words, words[d + 11], false).unwrap();
    let source_base = 8192usize;
    for vertex in 0..count {
        let mut inputs = [[0f32; 4]; 8];
        for (i, input) in inputs.iter_mut().enumerate() {
            let attr = words[attrs + i];
            let buffer = (attr & 511) as usize;
            let ptr = words[ab + buffer * 2];
            let size_stride = words[ab + buffer * 2 + 1];
            let index = match ptr & 63 {
                1 => vertex,
                2 => vertex >> (ptr >> 56 & 31),
                3 => vertex % 4,
                _ => panic!("unsupported input buffer"),
            };
            let relative = index * (size_stride as u32 as usize) + (attr >> 32) as usize;
            let format = (attr >> 22) & 255;
            let bytes = if format == 0xbb { 4 } else { 16 };
            assert!(relative + bytes <= (size_stride >> 32) as usize);
            let offset = ((ptr & 0x00ffffffffffffc0) - 0x101000) as usize + relative + source_base;
            for (k, value) in input.iter_mut().enumerate() {
                *value = match format {
                    0xbf => f32_at(code, offset + k * 4),
                    0xdd => u32_at(code, offset + k * 4) as i32 as f32,
                    0xbb => (u32_at(code, offset) >> (8 * k) & 255) as f32 / 255.,
                    _ => panic!("unhandled attribute format"),
                };
            }
        }
        let mut out = [[0f32; 4]; 9];
        out[0] = [0., 0., 0.5, 1.];
        for k in 0..2 {
            let pixel = inputs[0][k] * inputs[1][k + 2] + inputs[1][k];
            let clip = pixel * f32_at(code, const_at + k * 4) + if k == 0 { -1. } else { 1. };
            out[0][k] = clip * f32_at(code, sys_at + k * 4) + f32_at(code, sys_at + 16 + k * 4);
        }
        out[1..].copy_from_slice(&inputs);
        let kind = out[6][2];
        if (0.5..2.5).contains(&kind) {
            for v in &mut out[5] {
                *v *= 1. / 256.;
            }
            for v in &mut out[6][..2] {
                *v *= 1. / 256.;
            }
        }
        if kind == 4. {
            out[5][1] *= 1. / 255.;
        }
        if kind == 6. {
            out[5][1] *= 1. / 256.;
            out[5][3] *= 0.01;
            out[6][0] *= 1. / 255.;
        }
        for (k, value) in out[8].iter_mut().enumerate() {
            *value *= f32_at(
                code,
                const_at + 16 + (k % 2 + if kind == 5. { 2 } else { 0 }) * 4,
            );
        }
        out[8][1] = 1. - out[8][1];
        out[8][3] = -out[8][3];
        if defect == 1 {
            continue;
        }
        if defect == 2 {
            out[0][0] += 1.;
        }
        if defect == 3 {
            out[8][0] += 1.;
        }
        for (i, row) in out.iter().enumerate() {
            let attr = words[varying + i];
            let buffer = (attr & 511) as usize;
            let stride = words[vb + buffer * 2 + 1] as u32 as usize;
            let offset = vertex * stride + (attr >> 32) as usize;
            assert!(offset + 16 <= (words[vb + buffer * 2 + 1] >> 32) as usize);
            let base =
                translate(words, words[vb + buffer * 2] & 0x00ffffffffffffc0, true).unwrap() * 8;
            for (k, value) in row.iter().enumerate() {
                store(words, base + offset + k * 4, *value);
            }
        }
    }
    if defect == 4 && head == 0x100100 {
        words[6 * 512] ^= 1;
    }
    if defect == 5 && head == 0x100100 {
        words[dma_image::WORDS - 1] ^= 1;
    }
}
