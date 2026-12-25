//! Fixed, read-only inventory of the inherited display path. It cannot map a
//! buffer or authorize presentation. In particular a bus address is not a CPU
//! pointer, and a sampled mutex bit is not a retirement receipt.
use super::observation::Error;

pub const WORDS: usize = 40;
pub const READS: usize = 76;
pub const TRACE_RECORDS: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    Larb0,
    Rdma0,
    Dsi0,
    Mutex,
}
impl Block {
    pub const fn address(self) -> usize {
        match self {
            Self::Larb0 => 0x14017000,
            Self::Rdma0 => 0x1400b000,
            Self::Dsi0 => 0x14014000,
            Self::Mutex => 0x14016000,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Register {
    block: Block,
    offset: u16,
}
impl Register {
    pub const fn block(self) -> Block {
        self.block
    }
    pub const fn offset(self) -> usize {
        self.offset as usize
    }
}

// LARB port configuration, RDMA configuration, DSI configuration and the four
// display mutexes used by this exact board. No status acknowledgement or write
// interface exists. No unused range is scanned speculatively.
const REGISTERS: [Register; 38] = {
    let mut result = [Register {
        block: Block::Mutex,
        offset: 0,
    }; 38];
    result[0] = Register {
        block: Block::Larb0,
        offset: 0x380,
    };
    result[1] = Register {
        block: Block::Larb0,
        offset: 0x38c,
    };
    let rdma = [0x000, 0x004, 0x010, 0x014, 0x018, 0x024, 0x02c, 0xf00];
    let mut i = 0;
    while i < rdma.len() {
        result[2 + i] = Register {
            block: Block::Rdma0,
            offset: rdma[i],
        };
        i += 1;
    }
    let dsi = [0x000, 0x008, 0x00c, 0x010, 0x014];
    i = 0;
    while i < dsi.len() {
        result[10 + i] = Register {
            block: Block::Dsi0,
            offset: dsi[i],
        };
        i += 1;
    }
    result[15].offset = 0;
    result[16].offset = 4;
    result[17].offset = 8;
    i = 0;
    while i < 20 {
        result[18 + i].offset = 0x20 + (i / 5) as u16 * 0x20 + (i % 5) as u16 * 4;
        i += 1;
    }
    result
};
pub trait Registers {
    fn read(&mut self, register: Register) -> Result<u32, Error>;
}

pub struct Observation {
    words: [u32; WORDS],
    changed: u64,
}
impl Observation {
    pub fn capture(bus: &mut impl Registers) -> Result<Self, Error> {
        let mut words = [0; WORDS];
        for (word, register) in words.iter_mut().zip(REGISTERS) {
            *word = bus.read(register)?;
        }
        let mut changed = 0;
        for (index, register) in REGISTERS.into_iter().enumerate() {
            if bus.read(register)? != words[index] {
                changed |= 1 << index;
            }
        }
        Ok(Self { words, changed })
    }
    pub const fn words(&self) -> &[u32; WORDS] {
        &self.words
    }
    /// Keep every change, including status changes, instead of interpreting an
    /// equal sample as ownership or silently discarding a transient fault.
    pub const fn changed(&self) -> u64 {
        self.changed
    }
    pub fn encoded(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.words.chunks_exact(4).map(|v| {
            (
                u64::from(v[0]) | (u64::from(v[1]) << 32),
                u64::from(v[2]) | (u64::from(v[3]) << 32),
            )
        })
    }
}
