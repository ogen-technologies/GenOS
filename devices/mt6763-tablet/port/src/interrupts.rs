//! CPU0 non-secure GICv3 timer setup, preserving the secure distributor state.
//! No global distributor/group/route/LPI writes and no allocation in IRQ context.
use gen_boot::{be32, fdt::Fdt};

pub mod line;
pub mod polarity;
pub mod spi;

pub const TIMER: u32 = 30;
pub const SGI: u32 = 0x10000;
pub const ENABLE: u32 = SGI + 0x100;
pub const DISABLE: u32 = SGI + 0x180;
pub const CLEAR_PENDING: u32 = SGI + 0x280;
pub const PRIORITY: u32 = SGI + 0x400 + TIMER;
pub const CONFIG: u32 = SGI + 0xc04;
pub const TIMER_BIT: u32 = 1 << TIMER;
const EDGE: u32 = 2 << ((TIMER - 16) * 2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Identity,
    Security,
    Cpu,
    Busy,
    Transport,
}

pub trait Registers {
    fn distributor(&mut self, offset: u32) -> Result<u32, Error>;
    fn read(&mut self, offset: u32) -> Result<u32, Error>;
    fn write(&mut self, offset: u32, value: u32) -> Result<(), Error>;
    fn priority(&mut self) -> Result<u8, Error>;
    fn set_priority(&mut self, value: u8) -> Result<(), Error>;
}

pub fn timer_frequency(tree: &Fdt<'_>) -> Result<u64, Error> {
    if tree.required("/", "compatible").ok() != Some(b"mediatek,mt6763\0")
        || tree.required("/timer", "compatible").ok() != Some(b"arm,armv8-timer\0")
    {
        return Err(Error::Identity);
    }
    let interrupts = tree
        .required("/timer", "interrupts")
        .map_err(|_| Error::Identity)?;
    let expected = [1u32, 13, 8, 1, 14, 8, 1, 11, 8, 1, 10, 8];
    if interrupts.len() != 48
        || interrupts
            .chunks_exact(4)
            .zip(expected)
            .any(|(bytes, value)| be32(bytes) != Ok(value))
    {
        return Err(Error::Identity);
    }
    let hz = be32(
        tree.required("/timer", "clock-frequency")
            .map_err(|_| Error::Identity)?,
    )
    .map_err(|_| Error::Identity)?;
    if hz != 13_000_000 {
        return Err(Error::Identity);
    }
    Ok(u64::from(hz))
}

pub struct TimerPpi {
    priority: u8,
    configuration: u32,
}

fn wait(registers: &mut impl Registers) -> Result<(), Error> {
    for _ in 0..100_000 {
        if registers.read(0)? & 8 == 0 {
            return Ok(());
        }
        core::hint::spin_loop();
    }
    Err(Error::Busy)
}

impl TimerPpi {
    /// MMIO is mapped Device; the sole CPU has masked IRQs and established SRE.
    /// DS=0, ARE_NS=1 and enabled Group1A must match the observed LK handoff.
    pub fn prepare(registers: &mut impl Registers, mpidr: u64) -> Result<Self, Error> {
        let control = registers.distributor(0)?;
        if registers.distributor(0xffe8)? & 0xf0 != 0x30 || registers.read(0xffe8)? & 0xf0 != 0x30 {
            return Err(Error::Identity);
        }
        if control & ((1 << 31) | (1 << 6) | (1 << 4) | 2) != (1 << 4) | 2 {
            return Err(Error::Security);
        }
        let affinity = (mpidr as u32 & 0xffffff) | (((mpidr >> 32) as u32 & 255) << 24);
        if registers.read(0xc)? != affinity || registers.read(0x14)? & 6 != 0 {
            return Err(Error::Cpu);
        }
        let result = Self {
            priority: registers.priority()?,
            configuration: registers.read(CONFIG)?,
        };
        registers.write(DISABLE, TIMER_BIT)?;
        wait(registers)?;
        registers.set_priority(0x40)?;
        registers.write(CONFIG, result.configuration & !EDGE)?;
        registers.write(CLEAR_PENDING, TIMER_BIT)?;
        registers.write(ENABLE, TIMER_BIT)?;
        wait(registers)?;
        Ok(result)
    }

    pub fn stop(self, registers: &mut impl Registers) -> Result<(), Error> {
        registers.write(DISABLE, TIMER_BIT)?;
        wait(registers)?;
        registers.write(CLEAR_PENDING, TIMER_BIT)?;
        registers.set_priority(self.priority)?;
        let current = registers.read(CONFIG)?;
        registers.write(CONFIG, (current & !EDGE) | (self.configuration & EDGE))
    }
}
