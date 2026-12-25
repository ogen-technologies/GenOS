//! Bounded non-indexed quad tiler job, linked to the common instance encoders.
//! Trusted BSP staging only. No raw job chains, application shaders or MMIO.
use super::{
    Error, GPU_ID, GpuRange, geometry::QuadInputs, tiler::Workspace, varyings::QuadOutputs,
};
use crate::gpu::programs::Kind;

#[derive(Clone, Copy, Debug)]
pub struct QuadRequest {
    pub job_offset: usize,
    pub viewport_offset: usize,
    pub renderer_offset: usize,
    pub uniform_offset: usize,
    pub texture_offset: usize,
    pub sampler_offset: usize,
    pub thread_storage_offset: usize,
    pub job_index: u16,
}

/// One 256-byte Tiler Job and a 32-byte viewport, independent of instance count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuadJob {
    words: [u64; 32],
    viewport: [u64; 4],
    address: u64,
}
impl QuadJob {
    pub fn new(
        gpu_id: u32,
        commands: GpuRange,
        inputs: &QuadInputs,
        outputs: &QuadOutputs,
        workspace: &Workspace,
        request: QuadRequest,
    ) -> Result<Self, Error> {
        Self::for_program(
            gpu_id,
            commands,
            inputs,
            outputs,
            workspace,
            request,
            Kind::Geometry,
        )
    }

    pub(in crate::gpu) fn for_program(
        gpu_id: u32,
        commands: GpuRange,
        inputs: &QuadInputs,
        outputs: &QuadOutputs,
        workspace: &Workspace,
        request: QuadRequest,
        program: Kind,
    ) -> Result<Self, Error> {
        if gpu_id != GPU_ID {
            return Err(Error::Unsupported);
        }
        if request.job_index == 0 || inputs.count() != outputs.count() || program == Kind::Vertex {
            return Err(Error::Invalid);
        }
        let [ia, ib] = inputs.addresses();
        let [va, fa, vb] = outputs.addresses();
        let uniform_bytes = program.uniforms() * 8;
        let texture_bytes = program.textures() * 32;
        let regions = [
            (commands.address(request.job_offset, 256, 64)?, 256),
            (commands.address(request.viewport_offset, 32, 32)?, 32),
            (commands.address(request.renderer_offset, 80, 64)?, 80),
            (
                commands.address(request.uniform_offset, uniform_bytes, 8)?,
                uniform_bytes as u64,
            ),
            (
                commands.address(request.texture_offset, texture_bytes, 32)?,
                texture_bytes as u64,
            ),
            (
                commands.address(request.sampler_offset, texture_bytes, 32)?,
                texture_bytes as u64,
            ),
            (commands.address(request.thread_storage_offset, 32, 64)?, 32),
            (ia, 64),
            (ib, 48),
            (va, 72),
            (fa, 64),
            (vb, 48),
        ];
        for (i, &(at, bytes)) in regions.iter().enumerate() {
            if bytes == 0 {
                continue;
            }
            let offset = at.checked_sub(commands.start).ok_or(Error::Invalid)?;
            commands.address(
                usize::try_from(offset).map_err(|_| Error::Capacity)?,
                bytes as usize,
                8,
            )?;
            if regions[..i]
                .iter()
                .any(|&(other, size)| size != 0 && at < other + size && other < at + bytes)
            {
                return Err(Error::Invalid);
            }
        }
        let mut words = [0; 32];
        words[2] = (u64::from(request.job_index) << 16) | 0x80f; // Tiler, 64b, no prefetch
        words[4] = inputs.invocation();
        // Non-indexed triangle strip, four vertices per instance, split=6.
        // Both depth-clip planes enabled, no face culling or primitive restart.
        words[5] = (6 << 26) | (1 << 17) | (1 << 16) | (1 << 15) | 10;
        words[6] = 3 << 32;
        words[8] = u64::from(1f32.to_bits());
        words[9] = workspace.addresses()[1];
        words[16] = 3 | if inputs.count() > 1 { 2 << 16 } else { 0 };
        words[18] = outputs.positions();
        words[19] = if uniform_bytes == 0 { 0 } else { regions[3].0 };
        words[20] = regions[4].0;
        words[21] = regions[5].0;
        words[23] = regions[2].0;
        words[26] = vb;
        words[27] = fa;
        words[28] = regions[1].0;
        words[30] = regions[6].0;
        let [width, height] = workspace.extent();
        Ok(Self {
            words,
            viewport: [
                0xff800000_ff800000,
                0x7f800000_7f800000,
                u64::from(1f32.to_bits()) << 32,
                (u64::from(width - 1) << 32) | (u64::from(height - 1) << 48),
            ],
            address: regions[0].0,
        })
    }
    pub fn words(&self) -> &[u64; 32] {
        &self.words
    }
    pub fn viewport_words(&self) -> &[u64; 4] {
        &self.viewport
    }
    pub const fn address(&self) -> u64 {
        self.address
    }
}
