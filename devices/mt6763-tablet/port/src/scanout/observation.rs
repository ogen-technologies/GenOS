//! Bounded, read-only OVL0 handoff observation for the isolated Device Lab.
//! Two equal reads are evidence of the sampled configuration only. They never
//! establish DMA ownership, frame completion, an IOMMU mapping or retirement.

pub const WORDS: usize = 28;
pub const READS: usize = 54;
pub const TRACE_RECORDS: usize = 9;

/// These fields belong to the exact saved board's inherited OVL0. No generic
/// address constructor or write method exists in this observational interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Register(u16);
impl Register {
    pub const fn offset(self) -> u16 {
        self.0
    }
}
const REGISTERS: [Register; 27] = [
    Register(0x004),
    Register(0x008),
    Register(0x00c),
    Register(0x020),
    Register(0x024),
    Register(0x02c),
    Register(0x240),
    Register(0x030),
    Register(0x038),
    Register(0x03c),
    Register(0x044),
    Register(0xf40),
    Register(0x050),
    Register(0x058),
    Register(0x05c),
    Register(0x064),
    Register(0xf60),
    Register(0x070),
    Register(0x078),
    Register(0x07c),
    Register(0x084),
    Register(0xf80),
    Register(0x090),
    Register(0x098),
    Register(0x09c),
    Register(0x0a4),
    Register(0xfa0),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Transport,
}
pub trait Registers {
    fn read(&mut self, register: Register) -> Result<u32, Error>;
}

pub struct Observation {
    words: [u32; WORDS],
    repeat_equal: bool,
}
impl Observation {
    pub fn capture(bus: &mut impl Registers) -> Result<Self, Error> {
        let mut words = [0; WORDS];
        for (value, register) in words.iter_mut().zip(REGISTERS) {
            *value = bus.read(register)?;
        }
        let mut repeat_equal = true;
        for (index, register) in REGISTERS.into_iter().enumerate() {
            let value = bus.read(register)?;
            // IRQ status and FLOW may change naturally while the same public
            // source is displayed. Keep the first raw values, never ack them.
            if index != 1 && index != 6 && words[index] != value {
                repeat_equal = false;
            }
        }
        Ok(Self {
            words,
            repeat_equal,
        })
    }
    pub const fn words(&self) -> &[u32; WORDS] {
        &self.words
    }
    pub const fn repeat_equal(&self) -> bool {
        self.repeat_equal
    }
    pub fn same_configuration(&self, other: &Self) -> bool {
        self.words
            .iter()
            .zip(&other.words)
            .enumerate()
            .all(|(index, (a, b))| matches!(index, 1 | 6) || a == b)
    }
    /// Seven records carry all raw fields including disabled layers. The last
    /// word is reserved zero, so the host can reject a different wire layout.
    pub fn encoded(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.words.chunks_exact(4).map(|v| {
            (
                u64::from(v[0]) | (u64::from(v[1]) << 32),
                u64::from(v[2]) | (u64::from(v[3]) << 32),
            )
        })
    }
}
