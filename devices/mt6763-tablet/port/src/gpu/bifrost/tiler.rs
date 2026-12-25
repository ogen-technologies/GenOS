//! Initial v6 tiler workspace, owned by a future submission until retirement.
//!
//! This encoder neither maps memory nor submits a job. Heap and state must be
//! separate, writable GPU resources; shaders/inputs must not alias either one.
//! Initial descriptors may only be published before the GPU owns the workspace,
//! never copied over live state. Heap exhaustion must fail the submission; this
//! fixed budget does not authorize extending a mapping or allocating in an IRQ.
use super::{Error, GPU_ID, GpuRange, MAX_DIMENSION, permits_content};
use gen_graphics::resources::Content;

/// Exact capability observed on this board; not inferred from a product name.
pub const TILER_FEATURES: u32 = 0x809;
pub const HEAP_DESCRIPTOR_BYTES: usize = 32;
pub const CONTEXT_BYTES: usize = 192;

#[derive(Clone, Copy, Debug)]
pub struct WorkspaceRequest {
    pub width: u32,
    pub height: u32,
    pub content: Content,
    pub heap_offset: usize,
    /// Explicit allocation budget, including every byte the tiler may write.
    pub heap_bytes: usize,
    pub heap_descriptor_offset: usize,
    pub context_offset: usize,
}

/// Constant 240-byte staging object. No heap payload or framebuffer is copied.
/// The range owner must preserve mutable state through tiler/fragment completion
/// and retire both jobs before reuse, even on cancellation or security changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Workspace {
    heap: [u64; 4],
    context: [u64; 24],
    addresses: [u64; 2],
}

impl Workspace {
    pub fn new(
        gpu_id: u32,
        tiler_features: u32,
        heap: GpuRange,
        state: GpuRange,
        request: WorkspaceRequest,
    ) -> Result<Self, Error> {
        Self::in_epoch(gpu_id, tiler_features, heap, state, request, None)
    }
    pub(in crate::gpu) fn in_epoch(
        gpu_id: u32,
        tiler_features: u32,
        heap: GpuRange,
        state: GpuRange,
        request: WorkspaceRequest,
        epoch: Option<u64>,
    ) -> Result<Self, Error> {
        if gpu_id != GPU_ID
            || tiler_features != TILER_FEATURES
            || !permits_content(request.content, epoch)
        {
            return Err(Error::Unsupported);
        }
        if request.width == 0
            || request.height == 0
            || request.width > MAX_DIMENSION
            || request.height > MAX_DIMENSION
            || request.heap_bytes == 0
        {
            return Err(Error::Capacity);
        }
        if heap.overlaps(state) || !request.heap_bytes.is_multiple_of(4096) {
            return Err(Error::Invalid);
        }
        let size = u32::try_from(request.heap_bytes).map_err(|_| Error::Capacity)?;
        let base = heap.address(request.heap_offset, request.heap_bytes, 4096)?;
        let heap_desc = state.address(request.heap_descriptor_offset, HEAP_DESCRIPTOR_BYTES, 64)?;
        let context = state.address(request.context_offset, CONTEXT_BYTES, 64)?;
        if heap_desc < context + CONTEXT_BYTES as u64
            && context < heap_desc + HEAP_DESCRIPTOR_BYTES as u64
        {
            return Err(Error::Invalid);
        }
        // v6 Job Manager starts at base (no CSF heap-header adjustment).
        let mut result = Self {
            heap: [u64::from(size) << 32, base, base, base + u64::from(size)],
            context: [0; 24],
            addresses: [heap_desc, context],
        };
        // Eight hierarchy levels. Large targets omit the smallest bins, as in
        // the pinned v6 encoder. This is not a guarantee of sufficient heap.
        let hierarchy = if request.width.max(request.height) >= 4096 {
            0xfe
        } else {
            0xff
        };
        let extent = u64::from(request.width - 1) | (u64::from(request.height - 1) << 16);
        result.context[1] = hierarchy | (extent << 32);
        result.context[3] = heap_desc;
        // Single sample; polygon list, weights, internal state and padding
        // start at zero. No stale tile/primitive pointer crosses a submission.
        Ok(result)
    }

    pub fn heap_words(&self) -> &[u64; 4] {
        &self.heap
    }

    pub fn context_words(&self) -> &[u64; 24] {
        &self.context
    }

    /// Heap descriptor and context, within the same mutable state owner.
    pub const fn addresses(&self) -> [u64; 2] {
        self.addresses
    }

    pub const fn extent(&self) -> [u32; 2] {
        [
            ((self.context[1] >> 32) & 0xffff) as u32 + 1,
            ((self.context[1] >> 48) & 0xffff) as u32 + 1,
        ]
    }
}
