//! Two odd-sized RGBA8 clears across tile boundaries, without shader/scanout.
//! Layout is independently checked against the pinned Bifrost v6 descriptor ABI.
use super::{
    bifrost::{ClearFramebuffer, ClearRequest, GPU_ID, GpuRange},
    dma_image::{JOB_VA, RESULT_VA},
};
use gen_graphics::resources::{Content, Format, SurfaceDescriptor};
pub const WIDTHS: [usize; 2] = [17, 13];
pub const HEIGHTS: [usize; 2] = [17, 19];
pub const STRIDES: [usize; 2] = [128, 64];
pub const OFFSETS: [usize; 2] = [256, 2496];
pub const PIXELS: usize = WIDTHS[0] * HEIGHTS[0] + WIDTHS[1] * HEIGHTS[1];
pub const FRAMEBUFFERS: [u64; 2] = [JOB_VA + 256, JOB_VA + 512];

pub fn colors(memory_value: u64) -> [u64; 2] {
    let rgb = (memory_value as u32 ^ (memory_value >> 32) as u32) & 0xffffff;
    [rgb | 0xff000000, (rgb ^ 0xffffff) | 0xff000000].map(|c| u64::from(c) | (u64::from(c) << 32))
}
pub(super) struct Batch([ClearFramebuffer; 2]);
impl Batch {
    pub(super) fn new(colors: [u64; 2]) -> Result<Self, gen_graphics::GraphicsError> {
        let commands = GpuRange::new(JOB_VA, 4096)?;
        let pixels = GpuRange::new(RESULT_VA, 4096)?;
        let encode = |i: usize| {
            ClearFramebuffer::new(
                GPU_ID,
                pixels,
                commands,
                ClearRequest {
                    surface: SurfaceDescriptor {
                        width: WIDTHS[i] as u32,
                        height: HEIGHTS[i] as u32,
                        stride_bytes: STRIDES[i],
                        format: Format::Rgba8,
                        content: Content::Public,
                    },
                    pixel_offset: OFFSETS[i],
                    framebuffer_offset: (FRAMEBUFFERS[i] - JOB_VA) as usize,
                    sample_offset: 1024,
                    rgba8: colors[i] as u32,
                },
            )
        };
        Ok(Self([encode(0)?, encode(1)?]))
    }
    pub(super) fn fragment_word(&self, job: usize, within: usize) -> Option<u64> {
        self.0.get(job)?.fragment_payload().get(within).copied()
    }
    pub(super) fn with_shader(mut self) -> Result<Self, gen_graphics::GraphicsError> {
        let commands = GpuRange::new(JOB_VA, 4096)?;
        for (i, fb) in self.0.iter_mut().enumerate() {
            *fb = fb.with_pre_frame(commands, super::shader_image::DRAWS[i])?;
        }
        Ok(self)
    }
    pub(super) fn descriptor_word(&self, within: usize) -> Option<u64> {
        for (i, fb) in self.0.iter().enumerate() {
            let start = (FRAMEBUFFERS[i] - JOB_VA) as usize / 8;
            if let Some(value) = within.checked_sub(start).and_then(|n| fb.words().get(n)) {
                return Some(*value);
            }
        }
        match within {
            128 | 144 => Some(0x00800080), // sample 0 and origin: (0.5,0.5)
            129..=159 => Some(0),
            _ => None,
        }
    }
}
pub(super) fn pixel_word(
    within: usize,
    colors: [u64; 2],
    completed: usize,
    guard: u64,
) -> Option<u64> {
    pixel_word_with(within, completed, guard, |i, _, _| colors[i] as u32)
}
pub(super) fn pixel_word_with(
    within: usize,
    completed: usize,
    guard: u64,
    pixel: impl Fn(usize, usize, usize) -> u32,
) -> Option<u64> {
    for i in 0..2 {
        let Some(offset) = (within * 8).checked_sub(OFFSETS[i]) else {
            continue;
        };
        let row = offset / STRIDES[i];
        let column = offset % STRIDES[i] / 4;
        if row < HEIGHTS[i] && column < WIDTHS[i] {
            let channel = |x| {
                let v = pixel(i, x, row);
                if completed > i + 1 { v } else { !v }
            };
            let low = u64::from(channel(column));
            let high = if column + 1 < WIDTHS[i] {
                u64::from(channel(column + 1)) << 32
            } else {
                guard & 0xffffffff00000000
            };
            return Some(low | high);
        }
    }
    None
}
