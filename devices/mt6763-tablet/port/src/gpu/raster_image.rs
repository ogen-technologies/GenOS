//! Public boot-only quad rasterization. One bounded vertex/tiler/fragment batch.
//! Immutable fixtures have a separate XML/TGSI oracle, never application input.
use super::{
    bifrost::{self, GPU_ID, GpuRange, geometry, raster, tiler, varyings, vertex},
    job_event::Slot,
};
use gen_graphics::{
    GraphicsError,
    resources::{Content, Format, SurfaceDescriptor},
};

pub const HEADS: [u64; 3] = [0x100000, 0x1000c0, 0x1001c0];
pub const WIDTH: usize = 19;
pub const HEIGHT: usize = 17;
pub const STRIDE: usize = 128;
pub const OFFSET: usize = 256;
// The first physical tiler run exhausted the 16 KiB diagnostic heap (JOB
// status 0x60). Reserve a fixed 512 KiB before publication; never grow it in
// an IRQ. This is a qualification budget, not a measured minimum for scenes.
pub const HEAP_BYTES: usize = 512 * 1024;
pub const HEAP_END_PAGE: usize = 6 + HEAP_BYTES / 4096;
// Two unmapped trailing pages retain sentinels beyond the hardware-owned heap.
pub const BYTES: usize = (HEAP_END_PAGE + 2) * 4096;
pub const LOCK_ADDRESS: u32 = 0x100013; // 1 MiB at 0x100000, including holes
pub const VARYINGS_PA: u64 = super::shader_code::BASE + 16384;
pub const STATE_PA: u64 = super::shader_code::BASE + 20480;
pub const HEAP_PA: u64 = super::shader_code::BASE + 24576;
pub const VARYINGS_VA: u64 = 0x104000;
pub const STATE_VA: u64 = 0x105000;
pub const HEAP_VA: u64 = 0x106000;
const COMMANDS: &[u8; 4096] = include_bytes!("shaders/compositor-raster.bindings");
const INPUTS: &[u8; 4096] = include_bytes!("shaders/compositor-raster.inputs");
const OUTPUTS: &[u8; 4096] = include_bytes!("shaders/compositor-raster.outputs");
const PIXELS: &[u8; WIDTH * HEIGHT * 4] = include_bytes!("shaders/compositor-raster.rgba");

fn range(address: u64, bytes: usize) -> GpuRange {
    GpuRange::new(address, bytes).expect("fixed owned diagnostic range")
}
pub(super) fn workspace() -> tiler::Workspace {
    tiler::Workspace::new(
        GPU_ID,
        tiler::TILER_FEATURES,
        range(HEAP_VA, HEAP_BYTES),
        range(STATE_VA, 4096),
        tiler::WorkspaceRequest {
            width: WIDTH as u32,
            height: HEIGHT as u32,
            content: Content::Public,
            heap_offset: 0,
            heap_bytes: HEAP_BYTES,
            heap_descriptor_offset: 0,
            context_offset: 64,
        },
    )
    .expect("fixed diagnostic workspace")
}
pub(super) struct Batch {
    inputs: geometry::QuadInputs,
    outputs: varyings::QuadOutputs,
    vertex: vertex::Job,
    tiler: raster::QuadJob,
    framebuffer: bifrost::ClearFramebuffer,
}
impl Batch {
    pub(super) fn new() -> Result<Self, GraphicsError> {
        let commands = range(0x100000, 4096);
        let workspace = workspace();
        let inputs = geometry::QuadInputs::new(
            GPU_ID,
            range(0x101000, 4096),
            commands,
            geometry::QuadRequest {
                count: 1,
                content: Content::Public,
                corners_offset: 0,
                instances_offset: 64,
                attributes_offset: 832,
                buffers_offset: 896,
            },
        )?;
        let outputs = varyings::QuadOutputs::new(
            GPU_ID,
            range(VARYINGS_VA, 4096),
            commands,
            varyings::QuadRequest {
                count: 1,
                content: Content::Public,
                positions_offset: 0,
                varyings_offset: 64,
                vertex_attributes_offset: 960,
                fragment_attributes_offset: 1088,
                buffers_offset: 1152,
            },
        )?;
        let vertex = vertex::Job::new(
            GPU_ID,
            commands,
            &inputs,
            &outputs,
            vertex::Request {
                job_offset: 0,
                renderer_offset: 512,
                uniform_offset: 768,
                thread_storage_offset: 704,
                job_index: 1,
            },
        )?;
        let tiler = raster::QuadJob::new(
            GPU_ID,
            commands,
            &inputs,
            &outputs,
            &workspace,
            raster::QuadRequest {
                job_offset: 192,
                viewport_offset: 1216,
                renderer_offset: 576,
                uniform_offset: 784,
                texture_offset: 1280,
                sampler_offset: 1312,
                thread_storage_offset: 704,
                job_index: 2,
            },
        )?;
        let framebuffer = bifrost::ClearFramebuffer::new(
            GPU_ID,
            range(0x102000, 4096),
            commands,
            bifrost::ClearRequest {
                surface: SurfaceDescriptor {
                    width: WIDTH as u32,
                    height: HEIGHT as u32,
                    stride_bytes: STRIDE,
                    format: Format::Rgba8,
                    content: Content::Public,
                },
                pixel_offset: OFFSET,
                framebuffer_offset: 1408,
                sample_offset: 1664,
                rgba8: 0xff00ff00,
            },
        )?
        .with_tiler(&workspace)?;
        Ok(Self {
            inputs,
            outputs,
            vertex,
            tiler,
            framebuffer,
        })
    }
    pub(super) fn command(&self, index: usize, completed: usize) -> Option<u64> {
        let at = index.checked_mul(8)?;
        for (n, head) in HEADS.into_iter().enumerate() {
            if at as u64 == head - 0x100000 {
                return Some(u64::from(completed > n));
            }
        }
        let regions: &[(usize, &[u64])] = &[
            (0, self.vertex.words()),
            (192, self.tiler.words()),
            (1216, self.tiler.viewport_words()),
            (832, self.inputs.attributes()),
            (896, self.inputs.buffers()),
            (960, self.outputs.vertex_attributes()),
            (1088, self.outputs.fragment_attributes()),
            (1152, self.outputs.buffers()),
            (1408, self.framebuffer.words()),
            (480, self.framebuffer.fragment_payload()),
        ];
        for &(offset, words) in regions {
            if let Some(v) = at
                .checked_sub(offset)
                .and_then(|relative| words.get(relative / 8))
            {
                return Some(*v);
            }
        }
        word(COMMANDS, index)
    }
}
fn word(bytes: &[u8], index: usize) -> Option<u64> {
    let at = index.checked_mul(8)?;
    bytes
        .get(at..at.checked_add(8)?)
        .map(|s| u64::from_le_bytes(s.try_into().unwrap()))
}
pub(super) fn source_word(index: usize) -> u64 {
    word(INPUTS, index).expect("bounded source")
}
pub(super) fn slot(index: usize) -> Slot {
    if index == 2 {
        Slot::Fragment
    } else {
        Slot::Vertex
    }
}
pub(super) fn result_word(index: usize, completed: usize) -> u64 {
    let mut value = 0x4f47454e444d4100 ^ (3072 + index) as u64;
    for lane in 0..2 {
        let at = index * 8 + lane * 4;
        if let Some(relative) = at.checked_sub(OFFSET) {
            let (x, y) = ((relative % STRIDE) / 4, relative / STRIDE);
            if x < WIDTH && y < HEIGHT {
                let pixel = u32::from_le_bytes(
                    PIXELS[(y * WIDTH + x) * 4..(y * WIDTH + x + 1) * 4]
                        .try_into()
                        .unwrap(),
                );
                let pixel = if completed == 3 { pixel } else { !pixel };
                value = (value & !(0xffffffff << (lane * 32))) | (u64::from(pixel) << (lane * 32));
            }
        }
    }
    value
}
pub(super) fn first_words() -> [u64; 2] {
    [
        result_word(OFFSET / 8, 3),
        result_word((OFFSET + STRIDE * 6 + 4 * 4) / 8, 3),
    ]
}
pub(super) fn output_word(index: usize) -> u64 {
    word(OUTPUTS, index).expect("bounded varying output")
}
pub(super) fn guard(index: usize) -> u64 {
    0x4f47454e54494c00 ^ index as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_encoders_match_the_complete_independent_raster_page() {
        let batch = Batch::new().unwrap();
        for i in 0..512 {
            assert_eq!(batch.command(i, 0), word(COMMANDS, i), "word {i}");
        }
        assert_eq!(batch.command(512, 0), None);
    }
    #[test]
    fn result_padding_and_each_unfinished_pixel_remain_exact() {
        for i in 0..512 {
            let value = result_word(i, 3);
            for stage in 0..3 {
                let initial = result_word(i, stage);
                for lane in 0..2 {
                    let at = i * 8 + lane * 4;
                    let active = at
                        .checked_sub(OFFSET)
                        .is_some_and(|o| o / STRIDE < HEIGHT && o % STRIDE < WIDTH * 4);
                    let before = (initial >> (lane * 32)) as u32;
                    let after = (value >> (lane * 32)) as u32;
                    assert_eq!(before, if active { !after } else { after });
                }
            }
        }
    }
}
