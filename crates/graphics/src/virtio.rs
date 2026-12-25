//! Checked VirtIO-GPU response headers, independent of MMIO or host pointers.
use crate::GraphicsError;

/// Borrowed request; the transport copies both slices into its own DMA memory.
#[derive(Clone, Copy)]
pub struct Request<'a> {
    pub kind: u32,
    pub context: u32,
    pub fenced: bool,
    pub payload: &'a [u32],
    pub tail: &'a [u32],
}
impl Request<'_> {
    pub const EMPTY: Self = Self {
        kind: 0,
        context: 0,
        fenced: false,
        payload: &[],
        tail: &[],
    };
    pub fn bytes(&self) -> Result<usize, GraphicsError> {
        self.payload
            .len()
            .checked_add(self.tail.len())
            .and_then(|words| words.checked_mul(4))
            .and_then(|bytes| bytes.checked_add(24))
            .ok_or(GraphicsError::Capacity)
    }
}

/// Validate the *whole* transaction before touching descriptors or publishing
/// an available index. No fence or slot is consumed on refusal.
pub fn validate_batch(
    requests: &[Request<'_>],
    free_slots: usize,
    fence: u64,
    request_capacity: usize,
) -> Result<u64, GraphicsError> {
    if requests.is_empty() {
        return Err(GraphicsError::Invalid);
    }
    if requests.len() > free_slots {
        return Err(GraphicsError::Busy);
    }
    let mut last_fence = fence;
    for request in requests {
        if request.bytes()? > request_capacity {
            return Err(GraphicsError::Capacity);
        }
        if request.fenced {
            last_fence = last_fence
                .checked_add(1)
                .filter(|n| *n < u64::from(u32::MAX))
                .ok_or(GraphicsError::DeviceLost)?;
        }
    }
    Ok(last_fence)
}

pub struct Response {
    pub kind: u32,
    pub flags: u32,
    pub bytes: u32,
    pub fence: u64,
}
pub fn verify(
    request: u32,
    response: Response,
    expected_fence: Option<u64>,
    capacity: usize,
) -> Result<(), GraphicsError> {
    let (kind, minimum) = match request {
        0x108 => (0x1102, 40),
        0x109 => (0x1103, 24),
        _ => (0x1100, 24),
    };
    if response.kind != kind
        || response.bytes < minimum
        || response.bytes as usize > capacity
        || response.flags != u32::from(expected_fence.is_some())
        || expected_fence.is_some_and(|id| response.fence != id)
    {
        Err(GraphicsError::DeviceLost)
    } else {
        Ok(())
    }
}
