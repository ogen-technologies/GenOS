//! Exact minimal rtc_bbpu_pwrdown(0) / PMIC_POWER_HOLD contract. No oscillator,
//! voltage, calibration, alarm retuning or arbitrary PMIC write API.
use super::{COMMAND, Counter, Error, Reader, Registers};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerError {
    Source(Error),
    ExternalPower,
}
impl From<Error> for PowerError {
    fn from(value: Error) -> Self {
        Self::Source(value)
    }
}
#[derive(Default)]
pub struct PowerOff {
    attempted: bool,
    failed: bool,
}
impl PowerOff {
    pub fn attempted(&self) -> bool {
        self.attempted
    }
    fn write(
        r: &mut impl Registers,
        c: &mut impl Counter,
        hz: u64,
        address: u32,
        value: u16,
    ) -> Result<(), Error> {
        Reader::wait(r, c, hz, false)?;
        r.write(
            COMMAND,
            (1 << 31) | ((address >> 1) << 16) | u32::from(value),
        )?;
        Reader::wait(r, c, hz, false)?;
        Ok(())
    }
    fn idle(r: &mut impl Registers, c: &mut impl Counter, hz: u64) -> Result<(), Error> {
        let start = c.now();
        for _ in 0..1024 {
            if Reader::read_address(r, c, hz, 0xa08)? & 0x40 == 0 {
                return Ok(());
            }
            if c.now().wrapping_sub(start) >= hz / 2 {
                break;
            }
        }
        Err(Error::Timeout)
    }
    /// Caller must synchronize storage and erase session keys first. A successful
    /// register transaction is not proof that the physical supply actually fell.
    pub fn request(
        &mut self,
        r: &mut impl Registers,
        c: &mut impl Counter,
        hz: u64,
    ) -> Result<(), PowerError> {
        if self.failed || self.attempted {
            return Err(Error::Failed.into());
        }
        if !(1_000_000..=1_000_000_000).contains(&hz) {
            return Err(Error::Invalid.into());
        }
        let result = (|| {
            if Reader::read_address(r, c, hz, 8)? != 0x5640 {
                return Err(Error::Identity.into());
            }
            if Reader::read_address(r, c, hz, 0x3c8)? & 0x10 != 0 {
                return Err(PowerError::ExternalPower);
            }
            Self::idle(r, c, hz)?;
            let hold = Reader::read_address(r, c, hz, 0x346)?;
            if hold & 1 == 0 {
                return Err(Error::Busy.into());
            }
            self.attempted = true;
            Self::write(r, c, hz, 0xa08, 0x4301)?;
            Self::write(r, c, hz, 0xa42, 1)?;
            Self::idle(r, c, hz)?;
            Self::write(r, c, hz, 0x346, hold & !1)?;
            Ok(())
        })();
        if result.is_err() && result != Err(PowerError::ExternalPower) {
            self.failed = true;
        }
        result
    }
}
