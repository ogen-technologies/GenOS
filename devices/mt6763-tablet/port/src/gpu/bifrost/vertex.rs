//! Vertex job for the shared compact-instance ABI. The resource owner retains
//! every input/output through retirement; construction never publishes work.
use super::{Error, GPU_ID, GpuRange, geometry::QuadInputs, varyings::QuadOutputs};

#[derive(Clone, Copy, Debug)]
pub struct Request {
    pub job_offset: usize,
    pub renderer_offset: usize,
    pub uniform_offset: usize,
    pub thread_storage_offset: usize,
    pub job_index: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Job {
    words: [u64; 24],
    address: u64,
}
impl Job {
    pub fn new(
        gpu_id: u32,
        commands: GpuRange,
        inputs: &QuadInputs,
        outputs: &QuadOutputs,
        request: Request,
    ) -> Result<Self, Error> {
        if gpu_id != GPU_ID {
            return Err(Error::Unsupported);
        }
        if request.job_index == 0 || inputs.count() != outputs.count() {
            return Err(Error::Invalid);
        }
        let [ia, ib] = inputs.addresses();
        let [va, fa, vb] = outputs.addresses();
        let regions = [
            (commands.address(request.job_offset, 192, 64)?, 192),
            (commands.address(request.renderer_offset, 64, 64)?, 64),
            // The pinned system vertex program uses application constants and
            // native viewport sysvals: two UBO descriptors, not one.
            (commands.address(request.uniform_offset, 16, 8)?, 16),
            (commands.address(request.thread_storage_offset, 32, 64)?, 32),
            (ia, 64),
            (ib, 48),
            (va, 72),
            (fa, 64),
            (vb, 48),
        ];
        for (i, &(at, size)) in regions.iter().enumerate() {
            commands.address(
                usize::try_from(at.checked_sub(commands.start).ok_or(Error::Invalid)?)
                    .map_err(|_| Error::Capacity)?,
                size,
                8,
            )?;
            if regions[..i]
                .iter()
                .any(|&(other, bytes)| at < other + bytes as u64 && other < at + size as u64)
            {
                return Err(Error::Invalid);
            }
        }
        let mut words = [0; 24];
        words[2] = (u64::from(request.job_index) << 16) | 0x80b; // Vertex, 64-bit, no prefetch
        words[4] = inputs.invocation();
        words[5] = 5 << 26; // v6 vertex job task split
        words[8] = 3 | if inputs.count() > 1 { 2 << 16 } else { 0 };
        words[11] = regions[2].0;
        words[15] = regions[1].0;
        words[16] = ib;
        words[17] = ia;
        words[18] = vb;
        words[19] = va;
        words[22] = regions[3].0;
        Ok(Self {
            words,
            address: regions[0].0,
        })
    }
    pub const fn words(&self) -> &[u64; 24] {
        &self.words
    }
    pub const fn address(&self) -> u64 {
        self.address
    }
}
