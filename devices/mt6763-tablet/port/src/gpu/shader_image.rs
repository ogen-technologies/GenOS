//! Fixed v6 pre-frame fragment bindings, independently compared with pinned XML.
//! Two odd-sized public surfaces reuse the qualified tile/stride/padding path.
use super::{clear_image, dma_image::JOB_VA, shader_code::CODE_VA};
pub const COLOR: u64 = 0xffff00ff_ffff00ff;
pub const CLEAR: u64 = 0xff00ff00_ff00ff00;
pub const DRAWS: [usize; 2] = [1280, 1664];
const STATE: usize = 2048;
const VIEWPORT: [usize; 2] = [2176, 2208];
const LOCAL: usize = 2240;
const COORDS: [usize; 2] = [2304, 2368];

/// Bind the fixed probe through the same checked texture encoder intended for
/// native compositor resources. Only descriptor words invoke validation; no
/// per-pixel work or floating-point conversion is introduced.
pub(super) fn texture_binding_word(
    within: usize,
    surface: usize,
    offsets: [usize; 3],
    filter: super::bifrost::Filter,
    coordinates: super::bifrost::Coordinates,
) -> Option<u64> {
    use super::bifrost::{GPU_ID, GpuRange, LinearTexture, TextureRequest};
    use gen_graphics::resources::{Content, Format, SurfaceDescriptor};
    let (part, word) =
        offsets
            .iter()
            .zip([4, 2, 4])
            .enumerate()
            .find_map(|(part, (offset, words))| {
                within
                    .checked_sub(offset / 8)
                    .filter(|word| *word < words)
                    .map(|word| (part, word))
            })?;
    let texture = LinearTexture::new(
        GPU_ID,
        GpuRange::new(super::shader_code::DATA_VA, 4096).expect("fixed source range"),
        GpuRange::new(JOB_VA, 4096).expect("fixed command range"),
        TextureRequest {
            surface: SurfaceDescriptor {
                width: clear_image::WIDTHS[surface] as u32,
                height: clear_image::HEIGHTS[surface] as u32,
                stride_bytes: clear_image::STRIDES[surface],
                format: Format::Rgba8,
                content: Content::Public,
            },
            pixel_offset: clear_image::OFFSETS[surface],
            descriptor_offset: offsets[0],
            plane_offset: offsets[1],
            sampler_offset: offsets[2],
            filter,
            coordinates,
        },
    )
    .expect("validated fixed texture bindings");
    Some(match part {
        0 => texture.texture_words()[word],
        1 => texture.plane_words()[word],
        _ => texture.sampler_words()[word],
    })
}

pub(super) fn word(within: usize, kind: super::shader_code::Kind) -> Option<u64> {
    if kind == super::shader_code::Kind::Materials {
        return super::materials_image::binding_word(within);
    }
    if kind == super::shader_code::Kind::Effects
        && let Some(value) = super::effects_image::binding_word(within)
    {
        return Some(value);
    }
    if kind == super::shader_code::Kind::Sampled
        && let Some(value) = super::sampled_image::binding_word(within)
    {
        return Some(value);
    }
    for i in 0..2 {
        if let Some(n) = within.checked_sub(DRAWS[i] / 8).filter(|n| *n < 48) {
            return Some(match n {
                0 => 3, // four components, 64-bit descriptor, padded(1)=0
                2 => JOB_VA + COORDS[i] as u64,
                7 => JOB_VA + STATE as u64,
                12 => JOB_VA + VIEWPORT[i] as u64,
                14 => JOB_VA + LOCAL as u64,
                _ => 0, // unused pre-frame1/post descriptors are inert
            });
        }
        if let Some(n) = within.checked_sub(VIEWPORT[i] / 8).filter(|n| *n < 4) {
            return Some(match n {
                0 => 0xff800000_ff800000, // -infinity
                1 => 0x7f800000_7f800000,
                2 => 0x3f800000_00000000, // z in [0,1]
                _ => {
                    (((clear_image::WIDTHS[i] - 1) as u64)
                        | (((clear_image::HEIGHTS[i] - 1) as u64) << 16))
                        << 32
                }
            });
        }
        if let Some(n) = within.checked_sub(COORDS[i] / 8).filter(|n| *n < 8) {
            // IEEE constants, no floating-point operation in the native owner.
            let widths = [0x41880000, 0x41500000]; // 17,13
            let heights = [0x41880000, 0x41980000]; // 17,19
            return Some(if n % 2 == 1 {
                0x3f800000_00000000 // (z=0,w=1)
            } else {
                let v = n / 2;
                (if v & 1 != 0 { widths[i] } else { 0 })
                    | ((if v & 2 != 0 { heights[i] } else { 0 }) << 32)
            });
        }
    }
    if let Some(n) = within.checked_sub(STATE / 8).filter(|n| *n < 10) {
        return state_word(n);
    }
    if let Some(n) = within.checked_sub(LOCAL / 8).filter(|n| *n < 4) {
        return Some(if n == 0 { 31 << 32 } else { 0 }); // no TLS/WLS
    }
    None
}
pub(super) fn state_word(n: usize) -> Option<u64> {
    if n < 10 {
        Some(match n {
            0 => CODE_VA,
            2 => 0x00980200,          // fixed depth, early Z/S, forward colour kill
            4 => 0x0000ffff_0700ffff, // stencil masks, ALWAYS depth, all samples
            5 => 0x024fff00_024fff00, // inert stencil: ALWAYS / REPLACE / 0xff
            6 => 0x80,                // compiler r60 coverage preload, no uniforms
            8 => 0xf0122122_00000a00, // opaque RGBA, round to framebuffer precision
            9 => 0x010ed688_00000019, // F32 -> RGBA8 tilebuffer, opaque 4 components
            _ => 0,
        })
    } else {
        None
    }
}
