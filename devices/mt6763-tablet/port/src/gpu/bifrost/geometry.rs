//! Input bindings for OGEN's compact 88-byte instances and four shared corners.
//! This is preparation only: no job, MMIO, mapping or publication authority.
//! Native vertex execution and tiler use must be qualified independently.
use super::{Error, GPU_ID, GpuRange, permits_content};
use gen_graphics::{
    MAX_COMMANDS,
    instance::{ATTRIBUTES, BYTES, Format},
    resources::Content,
};

#[derive(Clone, Copy, Debug)]
pub struct QuadRequest {
    pub count: usize,
    pub content: Content,
    /// Four float4 corners, in triangle-strip order, within the input owner.
    pub corners_offset: usize,
    /// The existing gen_graphics::instance wire format, without CPU expansion.
    pub instances_offset: usize,
    pub attributes_offset: usize,
    pub buffers_offset: usize,
}

/// Constant-size descriptors, independent of instance count. Their input owner
/// must stay alive and immutable until the future submission owner retires it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuadInputs {
    attributes: [u64; 8],
    buffers: [u64; 6],
    invocation: u64,
    addresses: [u64; 2],
    instance_size: u32,
}
impl QuadInputs {
    pub fn new(
        gpu_id: u32,
        inputs: GpuRange,
        commands: GpuRange,
        request: QuadRequest,
    ) -> Result<Self, Error> {
        Self::in_epoch(gpu_id, inputs, commands, request, None)
    }
    pub(in crate::gpu) fn in_epoch(
        gpu_id: u32,
        inputs: GpuRange,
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
        if inputs.overlaps(commands) {
            return Err(Error::Invalid);
        }
        let bytes = request.count.checked_mul(BYTES).ok_or(Error::Capacity)?;
        let buffer_bytes = u32::try_from(bytes).map_err(|_| Error::Capacity)?;
        let invocations = u32::try_from(request.count.checked_mul(4).ok_or(Error::Capacity)?)
            .map_err(|_| Error::Capacity)?;
        let corners = inputs.address(request.corners_offset, 64, 64)?;
        let instances = inputs.address(request.instances_offset, bytes, 64)?;
        let attributes = commands.address(request.attributes_offset, 64, 8)?;
        let buffers = commands.address(request.buffers_offset, 48, 32)?;
        if (corners < instances + bytes as u64 && instances < corners + 64)
            || (attributes < buffers + 48 && buffers < attributes + 64)
        {
            return Err(Error::Invalid);
        }
        let instanced = request.count > 1;
        let mut result = Self {
            attributes: [0; 8],
            buffers: [0; 6],
            // (workgroups x=1,y=4,z=count), local size 1 in every axis.
            // Non-instanced v6 graphics uses the documented Z shift=32 quirk.
            invocation: u64::from(invocations - 1)
                | ((if instanced { 2 } else { 32 }) << 54)
                | (2 << 60),
            addresses: [attributes, buffers],
            instance_size: if instanced { 4 } else { 1 },
        };
        result.attributes[0] = 0xbf688 << 10; // RGBA32F, buffer 0
        for (i, attribute) in ATTRIBUTES.iter().enumerate() {
            let format: u64 = match attribute.format {
                Format::Signed32x4 => 0xdd688,
                Format::Unorm8x4 => 0xbb688,
            };
            result.attributes[i + 1] = 1 | (format << 10) | (u64::from(attribute.offset) << 32);
        }
        // Four vertices are already a power-of-two padded count. Repeat the
        // corners modulo four; advance one instance after each four vertices.
        let divisor = if instanced { 2 << 56 } else { 0 };
        result.buffers = [
            corners | divisor | if instanced { 3 } else { 1 },
            (64 << 32) | 16,
            instances | divisor | if instanced { 2 } else { 1 },
            (u64::from(buffer_bytes) << 32) | if instanced { BYTES as u64 } else { 0 },
            1, // inert 1D terminator: no prefetch into another resource
            0,
        ];
        Ok(result)
    }
    pub fn attributes(&self) -> &[u64; 8] {
        &self.attributes
    }
    pub fn buffers(&self) -> &[u64; 6] {
        &self.buffers
    }
    pub const fn invocation(&self) -> u64 {
        self.invocation
    }
    pub const fn addresses(&self) -> [u64; 2] {
        self.addresses
    }
    /// Logical padded instance count for Draw; its padded field is encoded by
    /// the eventual draw encoder, not treated as an ordinary integer bitfield.
    pub const fn instance_size(&self) -> u32 {
        self.instance_size
    }
    pub const fn count(&self) -> usize {
        ((self.invocation as u32 as usize) + 1) / 4
    }
}
