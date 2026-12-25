//! Fixed diagnostic texture/varying/UBO bindings. No caller-supplied address.
//! The pinned v6 XML independently generates the complete descriptor fixture.
use super::{clear_image as layout, dma_image::JOB_VA, shader_image::DRAWS};

const SAMPLER: usize = 2432;
const TEXTURES: [usize; 2] = [2464, 2496];
const SURFACES: [usize; 2] = [2528, 2544];
const ATTRIBUTE: usize = 2560;
const VARYINGS: [usize; 2] = [2592, 2624];
const UBOS: [usize; 2] = [2656, 2664];
const UNIFORMS: [usize; 2] = [2688, 2704];
const COORDS: [usize; 2] = [2304, 2368];

fn source_pixel(surface: usize, x: usize, y: usize) -> u32 {
    // Small, bounded coordinates; the masks intentionally cycle byte colours.
    // Both axes and the surface identity contribute to every colour channel.
    let r = (31 + x * 13 + y * 7 + surface * 29) & 255;
    let g = (53 + x * 5 + y * 11 + surface * 31) & 255;
    let b = (71 + x * 17 + y * 3 + surface * 47) & 255;
    0xff000000 | r as u32 | ((g as u32) << 8) | ((b as u32) << 16)
}

pub(super) fn pixel(surface: usize, x: usize, y: usize) -> u32 {
    // The shader multiplies by (1,0,1,1) or (0,1,1,1). These exact factors
    // exercise UBO lookup without introducing a rounding tolerance in readback.
    source_pixel(surface, x, y) & if surface == 0 { 0xffff00ff } else { 0xffffff00 }
}

pub(super) fn first_words() -> [u64; 2] {
    [0, 1].map(|i| u64::from(pixel(i, 0, 0)) | (u64::from(pixel(i, 1, 0)) << 32))
}

pub(super) fn source_word(within: usize) -> u64 {
    let guard = 0x4f47454e_54455800 ^ within as u64;
    layout::pixel_word_with(within, 3, guard, source_pixel).unwrap_or(guard)
}

pub(super) fn binding_word(within: usize) -> Option<u64> {
    if within == 2048 / 8 + 1 {
        return Some(0x00010000_00010001); // one varying, sampler and texture
    }
    if within == 2048 / 8 + 2 {
        return Some(0x00980a01); // one UBO and compiler's contains-barrier bit
    }
    if within == ATTRIBUTE / 8 {
        return Some(0xafb08 << 10); // RG32F / RG01, no offset enable on v6
    }
    for i in 0..2 {
        if let Some(n) = within.checked_sub(DRAWS[i] / 8).filter(|n| *n < 16) {
            let at = match n {
                3 => UBOS[i],
                4 => TEXTURES[i],
                5 => SAMPLER,
                10 => VARYINGS[i],
                11 => ATTRIBUTE,
                _ => continue,
            };
            return Some(JOB_VA + at as u64);
        }
        if let Some(value) = super::shader_image::texture_binding_word(
            within,
            i,
            [TEXTURES[i], SURFACES[i], SAMPLER],
            super::bifrost::Filter::Nearest,
            super::bifrost::Coordinates::Texels,
        ) {
            return Some(value);
        }
        if let Some(n) = within.checked_sub(VARYINGS[i] / 8).filter(|n| *n < 4) {
            return Some(match n {
                0 => (JOB_VA + COORDS[i] as u64) | 1,
                1 => (64 << 32) | 16, // four float4 positions, stride 16
                2 => 1,               // empty 1D terminator for Bifrost descriptor prefetch
                _ => 0,
            });
        }
        if within == UBOS[i] / 8 {
            return Some((JOB_VA + UNIFORMS[i] as u64) << 8); // one vec4
        }
        if let Some(n) = within.checked_sub(UNIFORMS[i] / 8).filter(|n| *n < 2) {
            return Some(if n == 1 {
                0x3f800000_3f800000
            } else if i == 0 {
                0x3f800000
            } else {
                0x3f800000_00000000
            });
        }
    }
    None
}
