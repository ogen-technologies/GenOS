//! Cold, storage-free reset qualification. No jobs, address spaces or DMA.
//! Entered only through the owner of an identified, powered GPU lease.
use super::power::Counter;

pub const PROPERTY_COUNT: usize = 41;
pub const PROPERTY_OFFSETS: [u16; PROPERTY_COUNT] = [
    0, 4, 8, 12, 16, 20, 24, 28, 0xa0, 0xa4, 0xa8, 0xac, 0x310, 0xb0, 0xb4, 0xb8, 0xbc, 0xc0, 0xc4,
    0xc8, 0xcc, 0xd0, 0xd4, 0xd8, 0xdc, 0xe0, 0xe4, 0xe8, 0xec, 0xf0, 0xf4, 0xf8, 0xfc, 0x100,
    0x104, 0x110, 0x114, 0x120, 0x124, 0xe00, 0xe04,
];
pub const PROPERTY_LABELS: [&str; PROPERTY_COUNT] = [
    "GPU_ID",
    "L2 feat.",
    "Shader feat.",
    "Tiler feat.",
    "Memory",
    "MMU",
    "AS",
    "JS",
    "Threads",
    "Workgroup",
    "Barrier",
    "Thread feat.",
    "TLS",
    "Texture 0",
    "Texture 1",
    "Texture 2",
    "Texture 3",
    "JS 00",
    "JS 01",
    "JS 02",
    "JS 03",
    "JS 04",
    "JS 05",
    "JS 06",
    "JS 07",
    "JS 08",
    "JS 09",
    "JS 10",
    "JS 11",
    "JS 12",
    "JS 13",
    "JS 14",
    "JS 15",
    "Shader LO",
    "Shader HI",
    "Tiler LO",
    "Tiler HI",
    "L2 LO",
    "L2 HI",
    "Stack LO",
    "Stack HI",
];
const RESET: u32 = 1 << 8;
const FAULTS: u32 = 0x81;
const MAX_POLLS: usize = 100_000;

/// The property constructor accepts only the exact saved getter's 41 offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Register(u16);
impl Register {
    pub const RAW: Self = Self(0x20);
    pub const CLEAR: Self = Self(0x24);
    pub const MASK: Self = Self(0x28);
    pub const STATUS: Self = Self(0x2c);
    pub const COMMAND: Self = Self(0x30);
    pub fn property(index: usize) -> Option<Self> {
        PROPERTY_OFFSETS.get(index).copied().map(Self)
    }
    pub const fn offset(self) -> u16 {
        self.0
    }
    pub const fn address(self) -> usize {
        0x13040000 + self.0 as usize
    }
    pub const fn permits_write(self, value: u32) -> bool {
        matches!((self.0, value), (0x24, RESET) | (0x28, 0) | (0x30, 1))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Error {
    Precondition = 1,
    Clock,
    Transport,
    Timeout,
    Fault,
    Changed,
    Topology,
}
pub trait Registers {
    fn read(&mut self, register: Register) -> Result<u32, Error>;
    fn write(&mut self, register: Register, value: u32) -> Result<(), Error>;
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    Admission = 0,
    Properties,
    Mask,
    Clear,
    Reset,
    Acknowledge,
    Verify,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub properties: Option<[u32; PROPERTY_COUNT]>,
    pub resets_completed: u8,
    pub stable: bool,
    pub phase: Phase,
    pub error: Option<Error>,
    pub last_register: Option<Register>,
    pub last_value: u32,
}
impl Report {
    pub const fn denied() -> Self {
        Self {
            properties: None,
            resets_completed: 0,
            stable: false,
            phase: Phase::Admission,
            error: Some(Error::Precondition),
            last_register: None,
            last_value: 0,
        }
    }
    pub fn code(self) -> u32 {
        if self.error.is_none() && self.stable && self.resets_completed == 2 {
            3
        } else {
            (self.error.map_or(Error::Precondition as u32, |e| e as u32) << 24)
                | ((self.phase as u32) << 16)
                | u32::from(self.resets_completed)
        }
    }
    fn read(&mut self, bus: &mut impl Registers, r: Register) -> Result<u32, Error> {
        self.last_register = Some(r);
        self.last_value = u32::MAX;
        let value = bus.read(r)?;
        self.last_value = value;
        // All-ones is valid in some capability bitfields, but never in IRQ state.
        if matches!(r, Register::RAW | Register::MASK | Register::STATUS) && value == u32::MAX {
            return Err(Error::Transport);
        }
        Ok(value)
    }
    fn write(&mut self, bus: &mut impl Registers, r: Register, value: u32) -> Result<(), Error> {
        self.last_register = Some(r);
        self.last_value = value;
        if !r.permits_write(value) {
            return Err(Error::Precondition);
        }
        bus.write(r, value)
    }
    fn wait(
        &mut self,
        bus: &mut impl Registers,
        clock: &mut impl Counter,
        expected: u32,
    ) -> Result<(), Error> {
        let start = clock.now();
        for _ in 0..MAX_POLLS {
            let value = self.read(bus, Register::RAW)?;
            if value & FAULTS != 0 {
                return Err(Error::Fault);
            }
            if value & RESET == expected {
                return Ok(());
            }
            // 500 ms matches the saved driver's reset deadline. The iteration
            // ceiling also terminates when the architectural counter freezes.
            if clock.now().wrapping_sub(start) >= 6_500_000 {
                break;
            }
        }
        Err(Error::Timeout)
    }
    fn properties(&mut self, bus: &mut impl Registers) -> Result<[u32; PROPERTY_COUNT], Error> {
        let mut words = [0; PROPERTY_COUNT];
        for (index, word) in words.iter_mut().enumerate() {
            *word = self.read(bus, Register::property(index).ok_or(Error::Precondition)?)?;
        }
        if words[0] != 0x60a00002 {
            return Err(Error::Changed);
        }
        // Keep the measured masks intact: neither bit count nor name grants DMA.
        if words[6] == 0
            || words[6] & !0xffff != 0
            || words[7] == 0
            || words[7] & !0xffff != 0
            || (words[33] | words[34]) == 0
            || (words[35] | words[36]) == 0
            || (words[37] | words[38]) == 0
        {
            return Err(Error::Topology);
        }
        Ok(words)
    }
    fn execute(&mut self, bus: &mut impl Registers, clock: &mut impl Counter) -> Result<(), Error> {
        self.phase = Phase::Properties;
        let before = self.properties(bus)?;
        self.properties = Some(before);
        for _ in 0..2 {
            self.phase = Phase::Mask;
            self.write(bus, Register::MASK, 0)?;
            if self.read(bus, Register::MASK)? != 0 || self.read(bus, Register::STATUS)? != 0 {
                return Err(Error::Precondition);
            }
            self.phase = Phase::Clear;
            self.write(bus, Register::CLEAR, RESET)?;
            self.wait(bus, clock, 0)?; // A stale completion cannot count as this reset.
            self.phase = Phase::Reset;
            self.write(bus, Register::COMMAND, 1)?;
            self.wait(bus, clock, RESET)?;
            self.phase = Phase::Acknowledge;
            self.write(bus, Register::CLEAR, RESET)?;
            self.wait(bus, clock, 0)?;
            self.resets_completed += 1;
            self.phase = Phase::Verify;
            if self.read(bus, Register::MASK)? != 0 || self.read(bus, Register::STATUS)? != 0 {
                return Err(Error::Precondition);
            }
            if self.properties(bus)? != before {
                return Err(Error::Changed);
            }
        }
        self.stable = true;
        Ok(())
    }
}
pub(super) fn run(bus: &mut impl Registers, clock: &mut impl Counter, hz: u64) -> Report {
    let mut report = Report::denied();
    report.error = if hz != 13_000_000 {
        Some(Error::Clock)
    } else {
        report.execute(bus, clock).err()
    };
    report
}

#[cfg(test)]
mod tests;
