//! Exact RTC fastboot flag from this board's original reboot path. This module
//! only prepares the flag; the caller must flush its storage before resetting.
use super::{COMMAND, Counter, Error, Reader, Registers};
const RTC_BUSY: u32 = 0x0a08;
const RTC_SPARE: u32 = 0x0a34;
const RTC_TRIGGER: u32 = 0x0a42;
const FASTBOOT: u16 = 1 << 13;
#[derive(Default)]
pub struct BootMode {
    failed: bool,
    requested: bool,
}
impl BootMode {
    fn write(
        r: &mut impl Registers,
        c: &mut impl Counter,
        hz: u64,
        address: u32,
        value: u16,
    ) -> Result<(), Error> {
        Reader::wait(r, c, hz, false)?;
        r.write(COMMAND, 1 << 31 | ((address >> 1) << 16) | u32::from(value))?;
        Reader::wait(r, c, hz, false)?;
        Ok(())
    }
    fn idle(r: &mut impl Registers, c: &mut impl Counter, hz: u64) -> Result<(), Error> {
        let began = c.now();
        for _ in 0..1024 {
            if Reader::read_address(r, c, hz, RTC_BUSY)? & 0x40 == 0 {
                return Ok(());
            }
            if c.now().wrapping_sub(began) >= hz / 2 {
                break;
            }
        }
        Err(Error::Timeout)
    }
    /// No generic boot reason or register value is accepted. This sets only
    /// RTC spare index5 (A34 bit13) and its trigger, preserving all other bits.
    /// Failure is latched, including uncertain writes. No automatic rollback
    /// can clear a concurrently changed RTC value.
    pub fn request_fastboot(
        &mut self,
        r: &mut impl Registers,
        c: &mut impl Counter,
        hz: u64,
    ) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Failed);
        }
        if self.requested {
            return Err(Error::Busy);
        }
        if !(1_000_000..=1_000_000_000).contains(&hz) {
            return Err(Error::Invalid);
        }
        let result = (|| {
            if Reader::read_address(r, c, hz, 8)? != 0x5640 {
                return Err(Error::Identity);
            }
            Self::idle(r, c, hz)?;
            let original = Reader::read_address(r, c, hz, RTC_SPARE)?;
            if original & FASTBOOT == 0 {
                Self::write(r, c, hz, RTC_SPARE, original | FASTBOOT)?;
                Self::write(r, c, hz, RTC_TRIGGER, 1)?;
                Self::idle(r, c, hz)?;
            }
            if Reader::read_address(r, c, hz, RTC_SPARE)? != original | FASTBOOT {
                return Err(Error::Transport);
            }
            self.requested = true;
            Ok(())
        })();
        if result.is_err() {
            self.failed = true;
        }
        result
    }
}
