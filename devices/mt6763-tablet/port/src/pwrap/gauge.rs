//! MT6356 current latch only, from this board's exact retained driver.
//! No charger setting, regulator, reset, coulomb counter or calibration write.
//! The BSP must retain its exclusive WACS2 lease until completion, and
//! quarantine it on failure. Each poll issues at most one WACS2 observation
//! and command/ack. This module never waits or allocates.
use super::{Error, Registers, transaction::Transaction};

// pmic_read/config_interface take this direct register address. In contrast,
// the current getter uses a field ID (0x4d9), resolved to OUTPUT by its table.
pub const CONTROL: u16 = 0x508;
pub const OUTPUT: u16 = 0x514;
const READY: u16 = 0x8000;
const HZ: u64 = 13_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub raw: u16,
    pub initial_control: u16,
    pub final_control: u16,
}
impl Sample {
    /// Reproduces the retained driver's 0.1 mA rounding with the verified
    /// DTS R_FG_VALUE=10 and CAR_TUNE_VALUE=93 (scaled 100 and 930).
    /// This is a firmware-equivalent estimate, not physical calibration.
    pub const fn reference_microamps(self) -> i32 {
        let magnitude = if self.raw & 0x8000 == 0 {
            self.raw
        } else {
            !self.raw
        };
        let tenths = (magnitude as u64 * 314_331 / 100_000) * 930 / 1000;
        let value = tenths as i32 * 100;
        if self.raw & 0x8000 == 0 {
            value
        } else {
            -value
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Phase {
    Identity = 1,
    Initial,
    Latch,
    WaitSet,
    Output,
    Release,
    WaitClear,
    Clear,
    Verify,
    Complete,
}

pub struct Current {
    phase: Phase,
    pending: Option<Transaction>,
    initial: u16,
    control: u16,
    raw: u16,
    began: Option<u64>,
    phase_began: u64,
    last: u64,
    polls: u16,
    failed: Option<Error>,
}
impl Default for Current {
    fn default() -> Self {
        Self::new()
    }
}
impl Current {
    pub const fn new() -> Self {
        Self {
            phase: Phase::Identity,
            pending: None,
            initial: 0,
            control: 0,
            raw: 0,
            began: None,
            phase_began: 0,
            last: 0,
            polls: 0,
            failed: None,
        }
    }
    pub fn diagnostic(&self) -> (u8, u16) {
        (self.phase as u8, self.control)
    }
    pub fn poll(&mut self, r: &mut impl Registers, now: u64) -> Result<Option<Sample>, Error> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        let result = self.step(r, now);
        if let Err(error) = result {
            self.failed = Some(error);
        }
        result
    }
    fn step(&mut self, r: &mut impl Registers, now: u64) -> Result<Option<Sample>, Error> {
        if self.phase == Phase::Complete {
            return Ok(Some(Sample {
                raw: self.raw,
                initial_control: self.initial,
                final_control: self.control,
            }));
        }
        if self.began.is_some() && now.wrapping_sub(self.last) > i64::MAX as u64 {
            return Err(Error::Invalid);
        }
        let start = *self.began.get_or_insert(now);
        if self.polls == 0 {
            self.phase_began = now;
        }
        self.last = now;
        self.polls += 1;
        if self.polls > 4096
            || now.wrapping_sub(start) >= HZ / 10
            || matches!(self.phase, Phase::WaitSet | Phase::WaitClear)
                && now.wrapping_sub(self.phase_began) >= HZ / 50
        {
            return Err(Error::Timeout);
        }
        if self.pending.is_none() {
            self.pending = Some(self.request(now));
        }
        let Some(value) = self.pending.as_mut().unwrap().poll(r, now)? else {
            return Ok(None);
        };
        self.pending = None;
        let next = match self.phase {
            Phase::Identity => {
                if value != 0x5640 {
                    return Err(Error::Identity);
                }
                Phase::Initial
            }
            Phase::Initial => {
                self.control = value;
                self.initial = value;
                if value & (READY | 15) != 0 {
                    return Err(Error::Busy);
                }
                Phase::Latch
            }
            Phase::Latch => Phase::WaitSet,
            Phase::WaitSet => {
                self.observe_control(value)?;
                if value & READY == 0 {
                    return Ok(None);
                }
                Phase::Output
            }
            Phase::Output => {
                self.raw = value;
                Phase::Release
            }
            Phase::Release => Phase::WaitClear,
            Phase::WaitClear => {
                self.observe_control(value)?;
                if value & READY != 0 {
                    return Ok(None);
                }
                Phase::Clear
            }
            Phase::Clear => Phase::Verify,
            Phase::Verify => {
                self.control = value;
                if value != self.initial {
                    return Err(Error::Unavailable);
                }
                Phase::Complete
            }
            Phase::Complete => unreachable!(),
        };
        self.phase = next;
        self.phase_began = now;
        Ok(None)
    }
    fn observe_control(&mut self, value: u16) -> Result<(), Error> {
        self.control = value;
        if value & !(READY | 15) != self.initial & !(READY | 15) {
            return Err(Error::Unavailable);
        }
        Ok(())
    }
    fn request(&self, now: u64) -> Transaction {
        match self.phase {
            Phase::Identity => Transaction::read(8, now),
            Phase::Initial | Phase::WaitSet | Phase::WaitClear | Phase::Verify => {
                Transaction::read(CONTROL, now)
            }
            Phase::Output => Transaction::read(OUTPUT, now),
            Phase::Latch => Transaction::write(CONTROL, (self.control & !15) | 1, now),
            Phase::Release => Transaction::write(CONTROL, (self.control & !15) | 8, now),
            Phase::Clear => Transaction::write(CONTROL, self.control & !15, now),
            Phase::Complete => unreachable!(),
        }
    }
}
const _: () = assert!(core::mem::size_of::<Current>() <= 160);
