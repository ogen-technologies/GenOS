//! Exact DTB peripheral lines and a closed GIC transport allowlist.
//! Describing a line does not admit it or establish ownership of its source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    /// Mali control/reset, MMU and job slots respectively.
    Control,
    Mmu,
    Job,
    /// OVL0 frame completion; distinct from GPU rendering completion.
    Ovl0,
}
impl Line {
    pub const fn intid(self) -> u32 {
        match self {
            Self::Control => 290,
            Self::Mmu => 291,
            Self::Job => 292,
            Self::Ovl0 => 246,
        }
    }
    pub const fn bit(self) -> u32 {
        1 << (self.intid() % 32)
    }
    pub const fn polarity_address(self) -> usize {
        let word = (self.intid() as usize - 32) / 32;
        if word < 8 {
            0x0c530620 + word * 4
        } else {
            0x0c530690 + (word - 8) * 4
        }
    }
    pub const fn word_offset(self, base: u32) -> u32 {
        base + self.intid() / 32 * 4
    }
    pub const fn configuration(self) -> u32 {
        0xc00 + self.intid() / 16 * 4
    }
    pub const fn configuration_mask(self) -> u32 {
        3 << ((self.intid() % 16) * 2)
    }
    pub const fn readable(self, offset: u32) -> bool {
        matches!(offset, 0 | 4 | 0xffe8)
            || offset == self.word_offset(0x80)
            || offset == self.word_offset(0x100)
            || offset == self.word_offset(0x200)
            || offset == self.word_offset(0x300)
            || offset == self.configuration()
    }
    /// W1S/W1C operations may only affect this line. Configuration is a RMW
    /// whose unrelated bits must be preserved, including concurrent owners.
    pub const fn writable(self, offset: u32, value: u32, current: u32) -> bool {
        if offset == self.configuration() {
            (current ^ value) & !self.configuration_mask() == 0
        } else {
            (offset == self.word_offset(0x100)
                || offset == self.word_offset(0x180)
                || offset == self.word_offset(0x280))
                && value == self.bit()
        }
    }
}
