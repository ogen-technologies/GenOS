//! Link the system vertex outputs to its fragment inputs without CPU expansion.
//! The writable output owner stays alive through vertex, tiler and fragment
//! retirement. Constructing these descriptors grants no mapping or job access.
use super::{Error, GPU_ID, GpuRange, permits_content};
use gen_graphics::{MAX_COMMANDS, resources::Content};

pub const POSITION_STRIDE: usize = 16;
pub const VARYING_STRIDE: usize = 128;

#[derive(Clone, Copy, Debug)]
pub struct QuadRequest {
    pub count: usize,
    pub content: Content,
    pub positions_offset: usize,
    pub varyings_offset: usize,
    pub vertex_attributes_offset: usize,
    pub fragment_attributes_offset: usize,
    pub buffers_offset: usize,
}

/// 224 bytes, independent of the number of instances; no per-vertex staging.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuadOutputs {
    vertex: [u64; 9],
    fragment: [u64; 8],
    buffers: [u64; 6],
    addresses: [u64; 3],
    positions: u64,
    count: usize,
}
impl QuadOutputs {
    pub fn new(
        gpu_id: u32,
        outputs: GpuRange,
        commands: GpuRange,
        request: QuadRequest,
    ) -> Result<Self, Error> {
        Self::in_epoch(gpu_id, outputs, commands, request, None)
    }
    pub(in crate::gpu) fn in_epoch(
        gpu_id: u32,
        outputs: GpuRange,
        commands: GpuRange,
        request: QuadRequest,
        epoch: Option<u64>,
    ) -> Result<Self, Error> {
        if gpu_id != GPU_ID || !permits_content(request.content, epoch) {
            return Err(Error::Unsupported);
        }
        if request.count == 0 || request.count > MAX_COMMANDS {
            return Err(Error::Capacity);
        }
        if outputs.overlaps(commands) {
            return Err(Error::Invalid);
        }
        let vertices = request.count.checked_mul(4).ok_or(Error::Capacity)?;
        let sizes = [POSITION_STRIDE, VARYING_STRIDE].map(|stride| vertices * stride);
        let pos = outputs.address(request.positions_offset, sizes[0], 64)?;
        let vars = outputs.address(request.varyings_offset, sizes[1], 64)?;
        if pos < vars + sizes[1] as u64 && vars < pos + sizes[0] as u64 {
            return Err(Error::Invalid);
        }
        let regions = [
            (
                commands.address(request.vertex_attributes_offset, 72, 8)?,
                72,
            ),
            (
                commands.address(request.fragment_attributes_offset, 64, 8)?,
                64,
            ),
            (commands.address(request.buffers_offset, 48, 32)?, 48),
        ];
        for (i, &(at, bytes)) in regions.iter().enumerate() {
            if regions[..i]
                .iter()
                .any(|&(other, size)| at < other + size && other < at + bytes)
            {
                return Err(Error::Invalid);
            }
        }
        let mut vertex = [0; 9];
        let mut fragment = [0; 8];
        // SNAP4 is the GPU's transformed position representation. The general
        // varyings remain float32: no half conversion changes the UI shader ABI.
        vertex[0] = 1 | (0x5e688 << 10);
        for i in 0..8 {
            vertex[i + 1] = (0xbf688 << 10) | ((i as u64 * 16) << 32);
            fragment[i] =
                ((if i == 0 { 0xaf_b08 } else { 0xbf_688 }) << 10) | ((i as u64 * 16) << 32);
        }
        Ok(Self {
            vertex,
            fragment,
            buffers: [
                vars | 1,
                ((sizes[1] as u64) << 32) | VARYING_STRIDE as u64,
                pos | 1,
                ((sizes[0] as u64) << 32) | POSITION_STRIDE as u64,
                1,
                0,
            ],
            addresses: regions.map(|(at, _)| at),
            positions: pos,
            count: request.count,
        })
    }
    pub fn vertex_attributes(&self) -> &[u64; 9] {
        &self.vertex
    }
    pub fn fragment_attributes(&self) -> &[u64; 8] {
        &self.fragment
    }
    pub fn buffers(&self) -> &[u64; 6] {
        &self.buffers
    }
    /// Vertex attributes, fragment attributes, common buffer descriptors.
    pub const fn addresses(&self) -> [u64; 3] {
        self.addresses
    }
    pub const fn positions(&self) -> u64 {
        self.positions
    }
    pub const fn count(&self) -> usize {
        self.count
    }
}
