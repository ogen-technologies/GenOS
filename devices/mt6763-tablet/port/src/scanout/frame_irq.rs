//! Bounded OVL0 frame-end observations. No address/layer switch, DMA or vblank
//! claim: an OVL frame-end alone does not prove panel presentation or retirement.
use crate::interrupts::spi::Error;

pub const FRAME_END: u32 = 2;
pub const UNDERFLOW: u32 = 4;
// Frame underflow, RDMA EOF/SMI faults and abnormal start-of-frame. Reset-done,
// commit and normal frame-start bits are observations, not rendering errors.
pub const ERRORS: u32 = UNDERFLOW | 0x3fe0;
pub const TARGET: u32 = 16;
pub const TRACE_RECORDS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Register {
    Enable,
    Status,
}
impl Register {
    pub const fn offset(self) -> usize {
        match self {
            Self::Enable => 4,
            Self::Status => 8,
        }
    }
}
pub trait Registers {
    fn read(&mut self, register: Register) -> Result<u32, Error>;
    fn write(&mut self, register: Register, value: u32) -> Result<(), Error>;
}

#[derive(Default)]
pub struct Source {
    saved: Option<u32>,
    initial_status: u32,
    discarded_status: u32,
    changed: bool,
}
impl Source {
    pub const fn saved(&self) -> Option<u32> {
        self.saved
    }
    pub const fn initial_status(&self) -> u32 {
        self.initial_status
    }
    pub const fn discarded_status(&self) -> u32 {
        self.discarded_status
    }
    /// Only after the GIC lease has claimed this disabled, inactive line.
    /// Save rollback intent before changing the peripheral's interrupt mask.
    pub fn suspend(&mut self, bus: &mut impl Registers) -> Result<(), Error> {
        if self.saved.is_some() {
            return Err(Error::Owned);
        }
        self.saved = Some(bus.read(Register::Enable)?);
        self.changed = true;
        self.initial_status = self.mask_and_acknowledge(bus)?;
        Ok(())
    }
    pub fn arm(&mut self, bus: &mut impl Registers) -> Result<(), Error> {
        if !self.changed || bus.read(Register::Enable)? != 0 {
            return Err(Error::Owned);
        }
        // Clear accumulated events BEFORE exposing the source, never after it.
        let raw = bus.read(Register::Status)?;
        self.discarded_status |= raw;
        bus.write(Register::Status, !raw)?;
        if raw & ERRORS != 0 {
            return Err(Error::Readback);
        }
        bus.write(Register::Enable, FRAME_END)?;
        if bus.read(Register::Enable)? != FRAME_END {
            return Err(Error::Readback);
        }
        Ok(())
    }
    /// Constant work, suitable for a serialized ISR: mask, sample, acknowledge.
    /// The exact saved kernel confirms write-zero-to-clear, not write-one.
    pub fn mask_and_acknowledge(&self, bus: &mut impl Registers) -> Result<u32, Error> {
        if !self.changed {
            return Err(Error::Owned);
        }
        mask_and_acknowledge(bus)
    }
    /// Call only after GIC disable/inactive/route and board polarity restore.
    /// No stale status is re-injected. Failed writes retain rollback intent.
    pub fn restore(&mut self, bus: &mut impl Registers) -> Result<(), Error> {
        if !self.changed {
            return Ok(());
        }
        let saved = self.saved.ok_or(Error::Owned)?;
        bus.write(Register::Enable, saved)?;
        if bus.read(Register::Enable)? != saved {
            return Err(Error::Readback);
        }
        self.changed = false;
        Ok(())
    }
}

/// Caller owns the peripheral and serializes access with its CPU IRQ path.
/// Exactly four register operations, no retry, allocation or wait in the ISR.
pub fn mask_and_acknowledge(bus: &mut impl Registers) -> Result<u32, Error> {
    bus.write(Register::Enable, 0)?;
    if bus.read(Register::Enable)? != 0 {
        return Err(Error::Readback);
    }
    let raw = bus.read(Register::Status)?;
    bus.write(Register::Status, !raw)?;
    Ok(raw)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Series {
    pub count: u32,
    pub raw_union: u32,
    pub first: u64,
    pub last: u64,
    pub minimum: u64,
    pub maximum: u64,
}
impl Series {
    /// Fixed capacity, integer ticks. Invalid samples are retained as raw flags
    /// but never turn into a successful frame, timing or presentation event.
    pub fn sample(&mut self, raw: u32, ticks: u64) -> Result<(), Error> {
        self.raw_union |= raw;
        if self.count >= TARGET || raw & FRAME_END == 0 || raw & ERRORS != 0 {
            return Err(Error::Readback);
        }
        if self.count == 0 {
            self.first = ticks;
        } else {
            let delta = ticks
                .checked_sub(self.last)
                .filter(|v| *v != 0)
                .ok_or(Error::Readback)?;
            self.minimum = if self.count == 1 {
                delta
            } else {
                self.minimum.min(delta)
            };
            self.maximum = self.maximum.max(delta);
        }
        self.last = ticks;
        self.count += 1;
        Ok(())
    }
}
