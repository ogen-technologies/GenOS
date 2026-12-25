//! MT6763 I2C v1 FIFO diagnostic protocol. No DMA, IRQ ownership or GPIO/PMIC
//! writes. Caller must validate the exact bus and supply its exclusive clock.
use zeroize::Zeroize;
mod charger;
pub use charger::{Charger, Inherited};

#[derive(Clone, Copy)]
enum Target {
    Touch,
    Charger,
}
impl Target {
    const fn address(self) -> u16 {
        match self {
            Self::Touch => 0x80,
            Self::Charger => 0xd6,
        }
    }
}

pub const CONTROL: u16 = 0x10;
pub const TIMING: u16 = 0x20;
pub const STATUS: u16 = 0x0c;
pub const START: u16 = 0x24;
pub const DELAY: u16 = 0x1c;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Transport,
    Unavailable,
    Invalid,
    Busy,
    Timeout,
    Nack,
    Failed,
}
pub trait Registers {
    fn read(&mut self, offset: u16) -> Result<u16, Error>;
    fn write(&mut self, offset: u16, value: u16) -> Result<(), Error>;
}
pub trait Counter {
    fn now(&mut self) -> u64;
}

/// Two bounded board diagnostic configurations. Original400k reproduces the
/// exact installed driver's dividers with its observed 68.25 MHz input; the
/// name is not a measurement of the clock inherited from the bootloader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timing {
    Conservative,
    Original400k,
}

pub struct Pio {
    failed: bool,
}
impl Pio {
    pub fn init(registers: &mut impl Registers) -> Result<Self, Error> {
        Self::init_with(registers, Timing::Conservative)
    }

    pub fn init_with(registers: &mut impl Registers, timing: Timing) -> Result<Self, Error> {
        if registers.read(CONTROL)? == u16::MAX || registers.read(TIMING)? == u16::MAX {
            return Err(Error::Unavailable);
        }
        registers.write(0x50, 1)?;
        let mut cleared = false;
        for _ in 0..256 {
            if registers.read(0x50)? & 1 == 0 {
                cleared = true;
                break;
            }
        }
        if !cleared {
            return Err(Error::Timeout);
        }
        let (high, low, start) = match timing {
            Timing::Conservative => (0x031f, 0x00df, 0x8001),
            Timing::Original400k => (0x0107, 0x0012, 0x1801),
        };
        // No high-speed mode. clock-div=5 is encoded in both halves.
        for (offset, value) in [
            (8, 0),
            (0x40, 3),
            (0x70, 0x0404),
            (TIMING, high),
            // This exact v1-compatible controller also has an independent
            // low-period divider (proven at stock __mt_i2c_transfer+0x5ac).
            (0x2c, low),
            (0x48, 0),
            (0x28, start),
            (CONTROL, 0x28),
            (STATUS, 0x1ff),
        ] {
            registers.write(offset, value)?;
        }
        Ok(Self { failed: false })
    }

    /// Register selection + repeated-start read, exclusively for touch at 0x40.
    /// At most eight FIFO bytes; failures erase the output and latch closed.
    pub fn read(
        &mut self,
        registers: &mut impl Registers,
        counter: &mut impl Counter,
        hz: u64,
        register: u8,
        output: &mut [u8],
    ) -> Result<(), Error> {
        if output.is_empty() || output.len() > 8 || !(1_000_000..=1_000_000_000).contains(&hz) {
            return Err(Error::Invalid);
        }
        output.zeroize();
        if self.failed {
            return Err(Error::Failed);
        }
        let result = self.transfer(registers, counter, hz, register, output);
        if result.is_err() {
            output.zeroize();
            self.failed = true;
        }
        result
    }

    fn transfer(
        &mut self,
        r: &mut impl Registers,
        clock: &mut impl Counter,
        hz: u64,
        register: u8,
        output: &mut [u8],
    ) -> Result<(), Error> {
        Self::begin_read(r, register, output.len() as u16, Target::Touch)?;
        Self::wait(r, clock, hz)?;
        if usize::from((r.read(0x30)? >> 4) & 15) != output.len() {
            return Err(Error::Transport);
        }
        for byte in output.iter_mut() {
            *byte = r.read(0)? as u8;
        }
        r.write(STATUS, 0x1ff)?;
        Ok(())
    }

    // Shared controller protocol, never an externally selectable slave. The
    // touch writer remains fixed to 0x40; charger writes require a typed Change.
    fn begin_read(
        r: &mut impl Registers,
        register: u8,
        bytes: u16,
        target: Target,
    ) -> Result<(), Error> {
        if r.read(START)? & 1 != 0 {
            return Err(Error::Busy);
        }
        for (offset, value) in [
            (8, 0),
            (STATUS, 0x1ff),
            (0x38, 1),
            (CONTROL, 0x3a),
            (4, target.address()),
            (0x14, 1),
            (0x6c, bytes),
            (0x18, 2),
            (0, register as u16),
            (START, 1),
        ] {
            r.write(offset, value)?;
        }
        Ok(())
    }

    /// A single bounded register write for the controller's RAM loader; this
    /// API never changes slave address or exposes arbitrary bus transactions.
    pub fn write(
        &mut self,
        r: &mut impl Registers,
        clock: &mut impl Counter,
        hz: u64,
        register: u8,
        data: &[u8],
    ) -> Result<(), Error> {
        if data.is_empty() || data.len() > 7 || !(1_000_000..=1_000_000_000).contains(&hz) {
            return Err(Error::Invalid);
        }
        if self.failed {
            return Err(Error::Failed);
        }
        let result = (|| {
            Self::begin_write(r, register, data, Target::Touch)?;
            Self::wait(r, clock, hz)?;
            r.write(STATUS, 0x1ff)
        })();
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn begin_write(
        r: &mut impl Registers,
        register: u8,
        data: &[u8],
        target: Target,
    ) -> Result<(), Error> {
        if data.is_empty() || data.len() > 7 {
            return Err(Error::Invalid);
        }
        if r.read(START)? & 1 != 0 {
            return Err(Error::Busy);
        }
        for (offset, value) in [
            (8, 0),
            (STATUS, 0x1ff),
            (0x38, 1),
            (CONTROL, 0x28),
            // The exact original v1 driver programs DELAY_LEN=2 for
            // ordinary writes, independently of the combined-read path.
            (DELAY, 2),
            (4, target.address()),
            (0x14, data.len() as u16 + 1),
            (0x6c, 0),
            (0x18, 1),
            (0, register as u16),
        ] {
            r.write(offset, value)?;
        }
        for &byte in data {
            r.write(0, u16::from(byte))?;
        }
        r.write(START, 1)?;
        Ok(())
    }

    fn wait(r: &mut impl Registers, clock: &mut impl Counter, hz: u64) -> Result<(), Error> {
        let began = clock.now();
        let mut complete = false;
        // A fast CPU must not exhaust a short iteration count before a slow
        // on-wire byte completes. Time is primary; the count bounds a bad clock.
        for _ in 0..1_000_000 {
            let status = r.read(STATUS)?;
            if status & 0x0e != 0 {
                return Err(Error::Nack);
            }
            if status & 1 != 0 {
                complete = true;
                break;
            }
            if clock.now().wrapping_sub(began) >= hz / 50 {
                break;
            }
        }
        if !complete {
            return Err(Error::Timeout);
        }
        Ok(())
    }
}
