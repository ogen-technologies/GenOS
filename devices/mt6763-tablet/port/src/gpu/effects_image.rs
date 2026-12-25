//! System layer/blur programs through the isolated pre-frame owner.
//! Public fixtures only, exact clipping/alpha/guards, <=1 UNORM8 blur RGB error.
use super::{clear_image as layout, dma_image::JOB_VA, shader_code::CODE_VA, shader_image::DRAWS};

const SAMPLERS: [usize; 2] = [2432, 2464];
const TEXTURES: [usize; 2] = [2496, 2528];
const SURFACES: [usize; 2] = [2560, 2576];
const ATTRIBUTES: [usize; 2] = [2592, 2656];
const BUFFERS: [usize; 2] = [2720, 2752];
const STATES: [usize; 2] = [2048, 2816];
const VERTICES: [usize; 2] = [2944, 3456];
const UBO: usize = 2896;
const UNIFORMS: usize = 2912;
const PIXELS: &[u8; 536 * 4] = include_bytes!("shaders/compositor-effects.rgba");

pub(super) fn pixel(surface: usize, x: usize, y: usize) -> u32 {
    let start = (if surface == 0 { 0 } else { 17 * 17 } + y * layout::WIDTHS[surface] + x) * 4;
    u32::from_le_bytes(PIXELS[start..start + 4].try_into().unwrap())
}
pub(super) fn first_words() -> [u64; 2] {
    [0, 1].map(|i| u64::from(pixel(i, 0, 0)) | (u64::from(pixel(i, 1, 0)) << 32))
}
fn source_pixel(surface: usize, x: usize, y: usize) -> u32 {
    let values = [
        31 + x * 13 + y * 7 + surface * 29,
        53 + x * 5 + y * 11 + surface * 31,
        71 + x * 17 + y * 3 + surface * 47,
    ];
    let mut rgba = 0xff000000;
    for (c, value) in values.into_iter().enumerate() {
        // Even layer texels make half-opacity RGB exact; blur varies all axes.
        let value = if surface == 0 {
            (value & 127) * 2
        } else {
            value & 255
        };
        rgba |= (value as u32) << (c * 8);
    }
    rgba
}
pub(super) fn source_word(within: usize) -> u64 {
    let guard = 0x4f47454e_54455800 ^ within as u64;
    layout::pixel_word_with(within, 3, guard, source_pixel).unwrap_or(guard)
}

/// Tolerance is limited to completed blur RGB pixels. It never applies to
/// alpha, the adjacent half-word of odd rows, source data, code or padding.
pub(super) fn blur_error(
    within: usize,
    completed: usize,
    expected: u64,
    observed: u64,
) -> Option<u8> {
    let offset = (within * 8).checked_sub(layout::OFFSETS[1])?;
    let row = offset / layout::STRIDES[1];
    let column = offset % layout::STRIDES[1] / 4;
    if completed != 3 || row >= layout::HEIGHTS[1] || column >= layout::WIDTHS[1] {
        return None;
    }
    let mut maximum = 0;
    for lane in 0..2 {
        let e = (expected >> (lane * 32)) as u32;
        let o = (observed >> (lane * 32)) as u32;
        if column + lane >= layout::WIDTHS[1] {
            if e != o {
                return None;
            }
            continue;
        }
        if (e ^ o) & 0xff000000 != 0 {
            return None;
        }
        for channel in 0..3 {
            let delta = ((e >> (channel * 8)) as u8).abs_diff((o >> (channel * 8)) as u8);
            maximum = maximum.max(delta);
        }
    }
    (maximum <= 1).then_some(maximum)
}

pub(super) fn binding_word(within: usize) -> Option<u64> {
    if within == UBO / 8 {
        return Some((JOB_VA + UNIFORMS as u64) << 8);
    }
    if within == UNIFORMS / 8 {
        return Some(0x3d9d89d9);
    } // binary32 1/13, horizontal
    if within == UNIFORMS / 8 + 1 {
        return Some(0);
    }
    for i in 0..2 {
        if let Some(n) = within.checked_sub(STATES[i] / 8).filter(|n| *n < 10) {
            return match n {
                0 => Some(CODE_VA + i as u64 * 512),
                1 => Some(0x00080000_00010001), // eight varying slots, one sampler/texture
                2 => Some(if i == 0 { 0x00910a00 } else { 0x00980a01 }),
                _ => super::shader_image::state_word(n),
            };
        }
        if let Some(n) = within.checked_sub(DRAWS[i] / 8).filter(|n| *n < 16) {
            let at = match n {
                3 if i == 1 => UBO,
                4 => TEXTURES[i],
                5 => SAMPLERS[i],
                7 => STATES[i],
                10 => BUFFERS[i],
                11 => ATTRIBUTES[i],
                _ => continue,
            };
            return Some(JOB_VA + at as u64);
        }
        if let Some(value) = super::shader_image::texture_binding_word(
            within,
            i,
            [TEXTURES[i], SURFACES[i], SAMPLERS[i]],
            if i == 0 {
                super::bifrost::Filter::Nearest
            } else {
                super::bifrost::Filter::Linear
            },
            super::bifrost::Coordinates::Normalized,
        ) {
            return Some(value);
        }
        if let Some(n) = within.checked_sub(ATTRIBUTES[i] / 8).filter(|n| *n < 8) {
            return Some(((n as u64 * 16) << 32) | (if n == 0 { 0xafb08 } else { 0xbf688 } << 10));
        }
        if let Some(n) = within.checked_sub(BUFFERS[i] / 8).filter(|n| *n < 4) {
            return Some(match n {
                0 => (JOB_VA + VERTICES[i] as u64) | 1,
                1 => (512 << 32) | 128,
                2 => 1,
                _ => 0,
            });
        }
        if let Some(n) = within.checked_sub(VERTICES[i] / 8).filter(|n| *n < 64) {
            let vertex = n / 16;
            return Some(match n % 16 {
                0 => {
                    (if vertex & 1 != 0 { 0x3f800000 } else { 0 })
                        | (if vertex & 2 != 0 {
                            0x3f800000_00000000
                        } else {
                            0
                        })
                }
                1 | 15 => 0x3f800000_00000000 | if n % 16 == 15 { 0x3f800000 } else { 0 },
                3 => {
                    if i == 0 {
                        0x41880000_41880000
                    } else {
                        0x41980000_41500000
                    }
                }
                5 => 0x3f000000_00000000,
                12 => 0x40400000_40000000,
                13 => 0x41600000_41700000,
                _ => 0,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blur_tolerance_does_not_relax_alpha_guard_or_incomplete_work() {
        let first = layout::OFFSETS[1] / 8;
        assert_eq!(
            blur_error(first, 3, 0xff808080_ff808080, 0xff817f80_ff7f8081),
            Some(1)
        );
        assert_eq!(
            blur_error(first, 3, 0xff808080_ff808080, 0xff808082_ff808080),
            None
        );
        assert_eq!(
            blur_error(first, 3, 0xff808080_ff808080, 0xfe808080_ff808080),
            None
        );
        assert_eq!(
            blur_error(first, 2, 0xff808080_ff808080, 0xff808080_ff808081),
            None
        );
        assert_eq!(
            blur_error(first + 6, 3, 0x12345678_ff808080, 0x12345679_ff808080),
            None
        );
        assert_eq!(blur_error(first + 7, 3, 0, 1), None);
        assert_eq!(blur_error(layout::OFFSETS[0] / 8, 3, 0, 1), None);
    }
}
