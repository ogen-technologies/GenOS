//! Immutable public fixture for the actual UI/glass programs; no app input.
//! The command page is generated and audited against the pinned v6 schema.
use super::clear_image as layout;

const BINDINGS: &[u8; 4096] = include_bytes!("shaders/compositor-materials.bindings");
const PIXELS: &[u8; 536 * 4] = include_bytes!("shaders/compositor-materials.rgba");
const COVERED: &[u8; 536] = include_bytes!("shaders/compositor-materials.mask");

fn index(surface: usize, x: usize, y: usize) -> usize {
    (if surface == 0 { 0 } else { 17 * 17 }) + y * layout::WIDTHS[surface] + x
}
pub(super) fn pixel(surface: usize, x: usize, y: usize) -> u32 {
    let at = index(surface, x, y) * 4;
    u32::from_le_bytes(PIXELS[at..at + 4].try_into().unwrap())
}
pub(super) fn first_words() -> [u64; 2] {
    [0, 1].map(|i| u64::from(pixel(i, 0, 0)) | (u64::from(pixel(i, 1, 0)) << 32))
}
pub(super) fn binding_word(within: usize) -> Option<u64> {
    for (surface, offsets) in [
        (0, [2496, 2560, 2432]),
        (1, [2528, 2576, 2464]),
        (1, [832, 896, 768]),
        (0, [864, 912, 800]),
    ] {
        if let Some(word) = super::shader_image::texture_binding_word(
            within,
            surface,
            offsets,
            super::bifrost::Filter::Linear,
            super::bifrost::Coordinates::Normalized,
        ) {
            return Some(word);
        }
    }
    let at = within.checked_mul(8)?;
    BINDINGS
        .get(at..at.checked_add(8)?)
        .map(|v| u64::from_le_bytes(v.try_into().unwrap()))
}
pub(super) fn source_word(within: usize) -> u64 {
    let guard = 0x4f47454e_54455800 ^ within as u64;
    layout::pixel_word_with(within, 3, guard, |surface, x, y| {
        if surface == 0 {
            return 0xff72665e;
        }
        (20 + x * 7 + y * 2) as u32
            | ((40 + x * 3 + y * 5) as u32) << 8
            | ((100 + x * 4 + y * 3) as u32) << 16
            | 0xff000000
    })
    .unwrap_or(guard)
}
/// One UNORM8 unit on active material pixels only. Clipped/discarded pixels,
/// unused halves, row padding, commands and private guards remain exact.
pub(super) fn pixel_error(
    within: usize,
    completed: usize,
    expected: u64,
    observed: u64,
) -> Option<u8> {
    if completed != 3 {
        return None;
    }
    for surface in 0..2 {
        let Some(offset) = (within * 8).checked_sub(layout::OFFSETS[surface]) else {
            continue;
        };
        let row = offset / layout::STRIDES[surface];
        let column = offset % layout::STRIDES[surface] / 4;
        if row >= layout::HEIGHTS[surface] || column >= layout::WIDTHS[surface] {
            continue;
        }
        let mut maximum = 0;
        for lane in 0..2 {
            let e = (expected >> (lane * 32)) as u32;
            let o = (observed >> (lane * 32)) as u32;
            if column + lane >= layout::WIDTHS[surface]
                || COVERED[index(surface, column + lane, row)] == 0
            {
                if e != o {
                    return None;
                }
                continue;
            }
            for channel in 0..4 {
                maximum =
                    maximum.max(((e >> (channel * 8)) as u8).abs_diff((o >> (channel * 8)) as u8));
            }
        }
        return (maximum <= 1).then_some(maximum);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_texture_encoder_preserves_the_entire_independent_command_page() {
        for (i, bytes) in BINDINGS.chunks_exact(8).enumerate() {
            assert_eq!(
                binding_word(i),
                Some(u64::from_le_bytes(bytes.try_into().unwrap()))
            );
        }
        assert_eq!(binding_word(512), None);
        assert_eq!(binding_word(usize::MAX), None);
    }
    #[test]
    fn material_error_never_tolerates_discard_padding_or_unfinished_work() {
        let first = layout::OFFSETS[0] / 8;
        assert_eq!(
            pixel_error(first, 3, 0x80808080_80808080, 0x817f8080_80808180),
            Some(1)
        );
        assert_eq!(
            pixel_error(first, 3, 0x80808080_80808080, 0x82808080_80808080),
            None
        );
        assert_eq!(pixel_error(first, 2, 0, 1), None);
        assert_eq!(pixel_error(layout::OFFSETS[1] / 8, 3, 0, 1), None);
        assert_eq!(pixel_error(first + 8, 3, 0, 1 << 32), None);
        assert_eq!(pixel_error(first + 9, 3, 0, 1), None);
    }
}
