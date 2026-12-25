//! Public boot-only execution of the system vertex shader on compact instances.
//! Two draws (one and two instances); no tiler, scanout or private input.
use super::{
    bifrost::{
        GPU_ID, GpuRange,
        geometry::{QuadInputs, QuadRequest},
    },
    job_event::Slot,
};
use gen_graphics::resources::Content;

const BINDINGS: &[u8; 4096] = include_bytes!("shaders/compositor-vertex.bindings");
const INPUTS: &[u8; 4096] = include_bytes!("shaders/compositor-vertex.inputs");
const OUTPUTS: &[u8; 4096] = include_bytes!("shaders/compositor-vertex.outputs");
pub const VERTICES: usize = 12;
pub const HEADS: [u64; 3] = [0x100000, 0x100040, 0x100100];
pub const OFFSETS: [usize; 2] = [256, 1024];

pub(super) fn slot(index: usize) -> Slot {
    if index == 0 {
        Slot::Fragment
    } else {
        Slot::Vertex
    }
}
fn word(bytes: &[u8; 4096], index: usize) -> Option<u64> {
    let at = index.checked_mul(8)?;
    bytes
        .get(at..at.checked_add(8)?)
        .map(|v| u64::from_le_bytes(v.try_into().unwrap()))
}
pub(super) fn command(index: usize, completed: usize) -> Option<u64> {
    for (i, head) in HEADS.into_iter().enumerate() {
        if index == (head as usize - 0x100000) / 8 {
            return Some(u64::from(completed > i));
        }
    }
    for batch in 0..2 {
        let attrs = 704 + batch * 64;
        let buffers = 832 + batch * 64;
        let at = index.checked_mul(8)?;
        // The runtime uses the common instance encoder. The whole command page
        // is also compared to an independently generated XML fixture in tests.
        if (attrs..attrs + 64).contains(&at) || (buffers..buffers + 48).contains(&at) {
            let input = QuadInputs::new(
                GPU_ID,
                GpuRange::new(0x101000, 4096).ok()?,
                GpuRange::new(0x100000, 4096).ok()?,
                QuadRequest {
                    count: batch + 1,
                    content: Content::Public,
                    corners_offset: 0,
                    instances_offset: if batch == 0 { 64 } else { 192 },
                    attributes_offset: attrs,
                    buffers_offset: buffers,
                },
            )
            .ok()?;
            return if at >= buffers {
                input.buffers().get((at - buffers) / 8).copied()
            } else {
                input.attributes().get((at - attrs) / 8).copied()
            };
        }
    }
    word(BINDINGS, index)
}
pub(super) fn source_word(index: usize) -> u64 {
    word(INPUTS, index).expect("bounded vertex input page")
}
pub(super) fn result_word(index: usize, completed: usize) -> u64 {
    for (batch, offset) in OFFSETS.into_iter().enumerate() {
        let bytes = (batch + 1) * 4 * 144;
        if completed > batch + 1 && (offset / 8..(offset + bytes) / 8).contains(&index) {
            return word(OUTPUTS, index).expect("bounded vertex output page");
        }
    }
    0x4f47454e_444d4100 ^ (3072 + index) as u64
}
pub(super) fn first_words() -> [u64; 2] {
    OFFSETS.map(|offset| word(OUTPUTS, offset / 8).unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn instance_encoder_matches_entire_independent_vertex_binding() {
        for i in 0..512 {
            assert_eq!(command(i, 0), word(BINDINGS, i), "word {i}");
        }
        assert_eq!(command(512, 0), None);
    }
    #[test]
    fn only_retired_draws_publish_exact_owned_outputs() {
        for completed in 0..=3 {
            for i in 0..512 {
                let changed = OFFSETS
                    .into_iter()
                    .enumerate()
                    .any(|(b, o)| completed > b + 1 && (o..o + (b + 1) * 576).contains(&(i * 8)));
                let expected = if changed {
                    word(OUTPUTS, i).unwrap()
                } else {
                    0x4f47454e_444d4100 ^ (3072 + i) as u64
                };
                assert_eq!(result_word(i, completed), expected);
            }
        }
    }
}
