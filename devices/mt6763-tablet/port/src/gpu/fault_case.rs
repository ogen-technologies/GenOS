//! Exact negative write cases for the public diagnostic arena, never app input.
use super::dma_image;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Case {
    Unmapped,
    ReadOnly,
}
impl Case {
    /// Matches the JS_CHAIN_FLAG in the diagnostic's fourth/fifth submission.
    pub const fn chain(self) -> bool {
        matches!(self, Self::ReadOnly)
    }
    pub const fn stop_command(self) -> u32 {
        if self.chain() { 7 } else { 5 }
    }
    pub const fn address(self) -> u64 {
        match self {
            Self::Unmapped => dma_image::JOB_VA + 4096,
            Self::ReadOnly => dma_image::RESULT_VA,
        }
    }
    pub const fn exception(self) -> u32 {
        match self {
            Self::Unmapped => 0xc3,
            Self::ReadOnly => 0xc8,
        }
    }
    pub fn matches(self, status: u32, address: u64) -> bool {
        // Exact level-3 translation or write-permission fault. Source ID and
        // decoder/slave bit are retained observations, not guessed constants.
        status & 0xff == self.exception()
            && status & 0x300 == 0x300
            && status & 0xf800 == 0
            && address == self.address()
    }
}
