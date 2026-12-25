//! Exact MT6763 WACS2 protocol. Typed observations, one touch enable bit and
//! a separate RTC fastboot flag; no voltage, reset or clock reconfiguration.
pub const COMMAND: u16 = 0xc20;
pub const STATUS: u16 = 0xc24;
pub const CLEAR_VALID: u16 = 0xc28;
const INITIALIZED: u32 = 1 << 21;
mod boot_mode;
mod gpu;
mod recovery;
mod transaction;
pub use boot_mode::BootMode;
pub use gpu::GpuRail;
pub use recovery::{RecoveryGuard, RecoveryState};
mod power;
pub use power::{PowerError, PowerOff};
pub mod analog;
pub mod gauge;
pub mod telemetry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Transport,
    Unavailable,
    Invalid,
    Busy,
    Timeout,
    Failed,
    Identity,
}

pub trait Registers {
    fn read(&mut self, offset: u16) -> Result<u32, Error>;
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error>;
}
pub trait Counter {
    fn now(&mut self) -> u64;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    PowerKey,
    Charger,
    ChipId,
    TouchEnable,
    TouchActual,
    TouchVoltage,
    GpuSramEnable,
    GpuSramActual,
    GpuSramVoltage,
    GpuSramRequestedVoltage,
    VprocEnable,
    VprocActual,
    VprocVoltage,
    VprocRequestedVoltage,
    VcoreEnable,
    VcoreActual,
    VcoreVoltage,
}
impl Field {
    const fn address(self) -> u32 {
        match self {
            Self::PowerKey => 0x26,
            Self::Charger => 0x3c8,
            Self::ChipId => 0x0008,
            Self::TouchEnable => 0x1060,
            Self::TouchActual => 0x1070,
            Self::TouchVoltage => 0x126e,
            Self::GpuSramEnable => 0x1146,
            Self::GpuSramActual => 0x1162,
            Self::GpuSramVoltage => 0x1160,
            Self::GpuSramRequestedVoltage => 0x118a,
            Self::VprocEnable => 0xb86,
            Self::VprocActual => 0xba2,
            Self::VprocVoltage => 0xba0,
            Self::VprocRequestedVoltage => 0xba8,
            Self::VcoreEnable => 0xbc6,
            Self::VcoreActual => 0xbe2,
            Self::VcoreVoltage => 0xbe0,
        }
    }
}

#[derive(Default)]
pub struct Reader {
    failed: bool,
}
impl Reader {
    /// Read commands have bit31 clear. No caller can supply another PMIC
    /// address or a write value. An unsuccessful transaction latches closed.
    pub fn read(
        &mut self,
        registers: &mut impl Registers,
        counter: &mut impl Counter,
        hz: u64,
        field: Field,
    ) -> Result<u16, Error> {
        if !(1_000_000..=1_000_000_000).contains(&hz) {
            return Err(Error::Invalid);
        }
        if self.failed {
            return Err(Error::Failed);
        }
        let result = Self::read_address(registers, counter, hz, field.address());
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    // Private to the typed PWRAP modules; no public arbitrary-PMIC address API.
    fn read_address(
        registers: &mut impl Registers,
        counter: &mut impl Counter,
        hz: u64,
        address: u32,
    ) -> Result<u16, Error> {
        Self::wait(registers, counter, hz, false)?;
        registers.write(COMMAND, (address >> 1) << 16)?;
        let value = Self::wait(registers, counter, hz, true)? as u16;
        registers.write(CLEAR_VALID, 1)?;
        Self::wait(registers, counter, hz, false)?;
        Ok(value)
    }

    fn wait(
        registers: &mut impl Registers,
        counter: &mut impl Counter,
        hz: u64,
        response: bool,
    ) -> Result<u32, Error> {
        let began = counter.now();
        let mut stale_cleared = false;
        for _ in 0..1_000_000 {
            let value = registers.read(STATUS)?;
            if value & INITIALIZED == 0 || value == u32::MAX {
                return Err(Error::Unavailable);
            }
            match (value >> 16) & 7 {
                6 if response => return Ok(value),
                0 if !response => return Ok(value),
                6 if !stale_cleared => {
                    registers.write(CLEAR_VALID, 1)?;
                    stale_cleared = true;
                }
                0 | 2 | 4 => {}
                _ => return Err(Error::Busy),
            }
            if counter.now().wrapping_sub(began) >= hz / 50 {
                return Err(Error::Timeout);
            }
        }
        Err(Error::Timeout)
    }

    fn touch_enable_value(
        registers: &mut impl Registers,
        counter: &mut impl Counter,
        hz: u64,
        value: u16,
    ) -> Result<(), Error> {
        Self::wait(registers, counter, hz, false)?;
        registers.write(COMMAND, (1 << 31) | (0x830 << 16) | u32::from(value))?;
        Self::wait(registers, counter, hz, false)?;
        Ok(())
    }
}

/// The guard records a write intention before issuing the command. Even a
/// failed activation must be followed by restore(); no Drop performs MMIO.
pub struct TouchRail {
    changed: bool,
}
impl Default for TouchRail {
    fn default() -> Self {
        Self::new()
    }
}
impl TouchRail {
    pub const fn new() -> Self {
        Self { changed: false }
    }
    pub fn changed(&self) -> bool {
        self.changed
    }

    fn identify(r: &mut impl Registers, c: &mut impl Counter, hz: u64) -> Result<Reader, Error> {
        let mut reader = Reader::default();
        if reader.read(r, c, hz, Field::ChipId)? != 0x5640
            || (reader.read(r, c, hz, Field::TouchVoltage)? >> 8) & 15 != 9
        {
            return Err(Error::Identity);
        }
        Ok(reader)
    }

    pub fn enable(
        &mut self,
        r: &mut impl Registers,
        c: &mut impl Counter,
        hz: u64,
    ) -> Result<(), Error> {
        if self.changed {
            return Err(Error::Busy);
        }
        let mut reader = Self::identify(r, c, hz)?;
        let original = reader.read(r, c, hz, Field::TouchEnable)?;
        if original & 1 == 0 {
            self.changed = true;
            Reader::touch_enable_value(r, c, hz, original | 1)?;
            if reader.read(r, c, hz, Field::TouchEnable)? != original | 1 {
                return Err(Error::Transport);
            }
        }
        let began = c.now();
        for _ in 0..10000 {
            if reader.read(r, c, hz, Field::TouchActual)? & (1 << 15) != 0 {
                return Ok(());
            }
            if c.now().wrapping_sub(began) >= hz / 50 {
                break;
            }
        }
        Err(Error::Timeout)
    }

    pub fn restore(
        &mut self,
        r: &mut impl Registers,
        c: &mut impl Counter,
        hz: u64,
    ) -> Result<(), Error> {
        if !self.changed {
            return Ok(());
        }
        let mut reader = Self::identify(r, c, hz)?;
        let current = reader.read(r, c, hz, Field::TouchEnable)?;
        if current & 1 != 0 {
            Reader::touch_enable_value(r, c, hz, current & !1)?;
        }
        if reader.read(r, c, hz, Field::TouchEnable)? & 1 != 0 {
            return Err(Error::Transport);
        }
        self.changed = false;
        Ok(())
    }
}
