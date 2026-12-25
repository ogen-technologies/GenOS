//! Bounded cache-maintenance steps within an already-owned GPU/AS lease.
//! No allocation, wait, power change, address-space revocation or pixel access.
//! Completion proves this operation only; display retirement is independent.
use super::memory::{Error, Register, Registers};

const DEADLINE: u64 = 6_500_000; // 500 ms at the qualified 13 MHz counter
pub(super) const SCENE_ADDRESS_BYTES: u64 = gen_graphics::MAX_GPU_BYTES as u64;

/// The enclosing owner must check its fault policy before each hardware step.
/// The negative-test owner can accept only its exact, already observed fault;
/// a normal renderer rejects every fault. No unchecked default is provided.
pub trait Access: Registers {
    fn check_faults(&mut self) -> Result<(), Error>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    Commands,
    Raster,
    Scanout,
    Stream,
    /// The scene encoder checks the entire mapped span before staging.
    Scene,
}
impl Range {
    const fn lock(self) -> u32 {
        match self {
            Self::Commands => 0x10000d,
            Self::Raster => super::raster_image::LOCK_ADDRESS,
            Self::Scanout => super::scanout_image::LOCK_ADDRESS,
            Self::Stream => super::stream_image::LOCK_ADDRESS,
            Self::Scene => u64::ilog2(SCENE_ADDRESS_BYTES) - 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    DrainIdle,
    DrainLocked,
    DrainFlushed,
    CleanStart,
    CleanCleared,
    CleanDone,
    CleanAcknowledged,
    Complete,
    Faulted,
}

pub struct Sync {
    state: State,
    range: Range,
    start: u64,
    last_tick: u64,
}

fn read(bus: &mut impl Access, offset: u16) -> Result<u32, Error> {
    match bus.read(Register::named(offset))? {
        u32::MAX => Err(Error::Transport),
        value => Ok(value),
    }
}
fn write(bus: &mut impl Access, offset: u16, value: u32) -> Result<(), Error> {
    bus.write(Register::named(offset), value)
}

impl Sync {
    /// The caller owns the mapped range and prevents new jobs until completion.
    /// This does not acquire AS ownership or accept arbitrary virtual addresses.
    pub const fn drain(range: Range, now: u64) -> Self {
        Self {
            state: State::DrainIdle,
            range,
            start: now,
            last_tick: now,
        }
    }
    /// Requires the L2 power lease. A stale CLEAN_COMPLETED bit is cleared and
    /// observed clear before starting; a stale event cannot complete this clean.
    pub const fn clean(now: u64) -> Self {
        Self {
            state: State::CleanStart,
            range: Range::Commands,
            start: now,
            last_tick: now,
        }
    }
    pub const fn complete(&self) -> bool {
        matches!(self.state, State::Complete)
    }

    /// One maintenance step, with at most one status read and three writes in
    /// addition to the owner's bounded fault check. No looping or sleeping.
    pub fn poll(&mut self, bus: &mut impl Access, now: u64) -> Result<bool, Error> {
        if self.state == State::Faulted {
            return Err(Error::Precondition);
        }
        if self.state == State::Complete {
            return Ok(true);
        }
        let result = self.step(bus, now);
        if result.is_err() {
            self.state = State::Faulted;
        }
        result
    }
    fn step(&mut self, bus: &mut impl Access, now: u64) -> Result<bool, Error> {
        if now < self.last_tick {
            return Err(Error::Clock);
        }
        if now - self.start >= DEADLINE {
            return Err(Error::Timeout);
        }
        self.last_tick = now;
        bus.check_faults()?;
        match self.state {
            State::DrainIdle => {
                if read(bus, 0x2428)? & 1 != 0 {
                    return Ok(false);
                }
                write(bus, 0x2410, self.range.lock())?;
                write(bus, 0x2414, 0)?;
                write(bus, 0x2418, 2)?;
                self.state = State::DrainLocked;
            }
            State::DrainLocked => {
                if read(bus, 0x2428)? & 1 != 0 {
                    return Ok(false);
                }
                write(bus, 0x2418, 5)?;
                self.state = State::DrainFlushed;
            }
            State::DrainFlushed => {
                if read(bus, 0x2428)? & 1 != 0 {
                    return Ok(false);
                }
                self.state = State::Complete;
            }
            State::CleanStart => {
                write(bus, 0x24, 0x20000)?;
                self.state = State::CleanCleared;
            }
            State::CleanCleared => {
                if read(bus, 0x20)? & 0x20000 != 0 {
                    return Ok(false);
                }
                write(bus, 0x30, 8)?;
                self.state = State::CleanDone;
            }
            State::CleanDone => {
                if read(bus, 0x20)? & 0x20000 == 0 {
                    return Ok(false);
                }
                write(bus, 0x24, 0x20000)?;
                self.state = State::CleanAcknowledged;
            }
            State::CleanAcknowledged => {
                if read(bus, 0x20)? & 0x20000 != 0 {
                    return Ok(false);
                }
                self.state = State::Complete;
            }
            State::Faulted | State::Complete => return Err(Error::Precondition),
        }
        Ok(self.complete())
    }
}
const _: () = assert!(core::mem::size_of::<Sync>() <= 32);
