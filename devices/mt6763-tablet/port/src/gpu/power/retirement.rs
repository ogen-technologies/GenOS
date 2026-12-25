//! Deferred form of the exact, already modeled G71 power-off sequence.
//! No voltage change, delay loop, allocation or independent domain ownership.
use super::{Closed, Domain, Error, Register, Registers};

#[derive(Clone, Copy)]
enum Op {
    Change(Register, u32, u32),
    Write(Register, u32),
    Wait(Register, u32, u32),
    AxiIdle,
}
use Op::{AxiIdle, Change, Wait, Write};
use Register::*;

// Same order and values as Access::close/Sequence::domain(false). Keep the
// physical acknowledgements: a posted gate command alone is never off proof.
const OPS: &[Op] = &[
    Change(ShutdownControl, 1, 0),
    Change(BusClockControl, 0, 1 << 17),
    Change(IdleSelect, 0xff, 3),
    Wait(IdleStatus, 4, 4),
    Write(GateSet, 0x400),
    Change(Way, 0x80, 0),
    AxiIdle,
    Write(BusSetSecond, 0x380000),
    Wait(BusStatusSecond, 1 << 21, 1 << 21),
    Write(BusSet, 0x600000),
    Wait(BusStatus, 0x600000, 0x600000),
    Change(Control(Domain::Core1), 0, 0x20),
    Wait(Control(Domain::Core1), 0x40, 0x40),
    Change(Control(Domain::Core1), 0, 2),
    Change(Control(Domain::Core1), 0, 0x10),
    Change(Control(Domain::Core1), 1, 0),
    Change(Control(Domain::Core1), 4, 0),
    Change(Control(Domain::Core1), 8, 0),
    Wait(Status, Domain::Core1.bit(), 0),
    Wait(StatusSecond, Domain::Core1.bit(), 0),
    Change(Control(Domain::Core0), 0, 0x20),
    Wait(Control(Domain::Core0), 0x40, 0x40),
    Change(Control(Domain::Core0), 0, 2),
    Change(Control(Domain::Core0), 0, 0x10),
    Change(Control(Domain::Core0), 1, 0),
    Change(Control(Domain::Core0), 4, 0),
    Change(Control(Domain::Core0), 8, 0),
    Wait(Status, Domain::Core0.bit(), 0),
    Wait(StatusSecond, Domain::Core0.bit(), 0),
    Change(Control(Domain::Mfg), 0, 0x300),
    Wait(Control(Domain::Mfg), 0x30000, 0x30000),
    Change(Control(Domain::Mfg), 0, 2),
    Change(Control(Domain::Mfg), 0, 0x10),
    Change(Control(Domain::Mfg), 1, 0),
    Change(Control(Domain::Mfg), 4, 0),
    Change(Control(Domain::Mfg), 8, 0),
    Wait(Status, Domain::Mfg.bit(), 0),
    Wait(StatusSecond, Domain::Mfg.bit(), 0),
    Change(Control(Domain::Async), 0, 2),
    Change(Control(Domain::Async), 0, 0x10),
    Change(Control(Domain::Async), 1, 0),
    Change(Control(Domain::Async), 4, 0),
    Change(Control(Domain::Async), 8, 0),
    Wait(Status, Domain::Async.bit(), 0),
    Wait(StatusSecond, Domain::Async.bit(), 0),
    Wait(Status, 0xc0800010, 0),
    Wait(StatusSecond, 0xc0800010, 0),
];

pub struct Retirement {
    index: usize,
    began: u64,
    last: u64,
    failed: Option<Error>,
    polls: u16,
}
impl Retirement {
    pub(super) const fn new(now: u64) -> Self {
        Self {
            index: 0,
            began: now,
            last: now,
            failed: None,
            polls: 0,
        }
    }

    /// At most one read and one write per call, with a 20 ms deadline for
    /// each operation. Caller must schedule another step; this never waits.
    pub fn poll(&mut self, bus: &mut impl Registers, now: u64) -> Result<Option<Closed>, Error> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        let result = self.step(bus, now);
        if let Err(error) = result {
            self.failed = Some(error);
        }
        result
    }

    fn step(&mut self, bus: &mut impl Registers, now: u64) -> Result<Option<Closed>, Error> {
        // Architectural counter wrap is valid; a backwards sample is not.
        if now.wrapping_sub(self.last) > i64::MAX as u64 {
            return Err(Error::Clock);
        }
        self.last = now;
        let Some(op) = OPS.get(self.index) else {
            return Ok(Some(Closed { _private: () }));
        };
        self.polls += 1;
        if self.polls > 4096 || now.wrapping_sub(self.began) >= 13_000_000 / 50 {
            return Err(Error::Timeout);
        }
        let mut read = |reg| {
            let value = bus.read(reg)?;
            if value == u32::MAX {
                return Err(Error::Transport);
            }
            Ok(value)
        };
        let ready = match *op {
            Change(reg, clear, set) => {
                let value = read(reg)?;
                bus.write(reg, value & !clear | set)?;
                true
            }
            Write(reg, value) => {
                bus.write(reg, value)?;
                true
            }
            Wait(reg, mask, expected) => read(reg)? & mask == expected,
            AxiIdle => {
                let value = read(AxiStatus)?;
                value & (1 << 24) != 0 || value & 0xc000 == 0
            }
        };
        if ready {
            self.index += 1;
            self.began = now;
            self.polls = 0;
        }
        Ok(None)
    }
}
