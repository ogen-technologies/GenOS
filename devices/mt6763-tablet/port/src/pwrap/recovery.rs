//! Owned RTC recovery latch. One bounded WACS operation per poll; no reset,
//! arbitrary register access, clock/charger programming or automatic retry.
use super::{Error, Registers, transaction::Transaction};

const CHIP: u16 = 8;
const BUSY: u16 = 0x0a08;
const SPARE: u16 = 0x0a34;
const TRIGGER: u16 = 0x0a42;
const RECOVERY: u16 = 1 << 4;
const RECOVERY_FIELD: u16 = 3 << 4;
const FASTBOOT: u16 = 1 << 13;
const DEADLINE: u64 = 13_000_000 / 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryState {
    Pending,
    Armed,
    Released,
}

#[derive(Clone, Copy)]
enum Phase {
    Identity,
    Idle,
    Before,
    Write,
    Trigger,
    Commit,
    After,
    Done,
}

/// The ownership witness is retained across a clean release/rearm. A failure
/// latches permanently, including a write whose acknowledgement was lost.
pub struct RecoveryGuard {
    phase: Phase,
    transaction: Option<Transaction>,
    began: u64,
    last: u64,
    polls: u16,
    expected: u16,
    release: bool,
    failed: Option<Error>,
}
impl RecoveryGuard {
    pub fn new(now: u64) -> Self {
        Self {
            phase: Phase::Identity,
            transaction: Some(Transaction::read(CHIP, now)),
            began: now,
            last: now,
            polls: 0,
            expected: 0,
            release: false,
            failed: None,
        }
    }
    pub fn state(&self) -> Result<RecoveryState, Error> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        Ok(if !matches!(self.phase, Phase::Done) {
            RecoveryState::Pending
        } else if self.release {
            RecoveryState::Released
        } else {
            RecoveryState::Armed
        })
    }
    /// Called only after durable OS quiescence, before a voluntary reset/off.
    pub fn release(&mut self, now: u64) -> Result<(), Error> {
        self.begin(true, now)
    }
    /// A refused shutdown (USB reconnected) must rearm before maintenance resumes.
    pub fn rearm(&mut self, now: u64) -> Result<(), Error> {
        self.begin(false, now)
    }
    fn begin(&mut self, release: bool, now: u64) -> Result<(), Error> {
        let expected = if release {
            RecoveryState::Armed
        } else {
            RecoveryState::Released
        };
        if self.state()? != expected {
            return Err(Error::Busy);
        }
        if now.wrapping_sub(self.last) > i64::MAX as u64 {
            self.failed = Some(Error::Invalid);
            return Err(Error::Invalid);
        }
        self.phase = Phase::Identity;
        self.transaction = Some(Transaction::read(CHIP, now));
        self.began = now;
        self.last = now;
        self.polls = 0;
        self.release = release;
        Ok(())
    }
    pub fn poll(&mut self, bus: &mut impl Registers, now: u64) -> Result<RecoveryState, Error> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        let result = self.step(bus, now);
        if let Err(error) = result {
            self.failed = Some(error);
        }
        result
    }
    /// Charge/GPU may still own WACS. Deferral consumes the same deadline and
    /// poll budget without reading or clearing another owner's response.
    pub fn defer(&mut self, now: u64) -> Result<RecoveryState, Error> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        if let Err(error) = self.bound(now) {
            self.failed = Some(error);
            return Err(error);
        }
        self.state()
    }
    fn bound(&mut self, now: u64) -> Result<(), Error> {
        if now.wrapping_sub(self.last) > i64::MAX as u64 {
            return Err(Error::Invalid);
        }
        self.last = now;
        if matches!(self.phase, Phase::Done) {
            return Ok(());
        }
        self.polls = self.polls.checked_add(1).ok_or(Error::Timeout)?;
        if self.polls > 8192 || now.wrapping_sub(self.began) >= DEADLINE {
            return Err(Error::Timeout);
        }
        Ok(())
    }
    fn step(&mut self, bus: &mut impl Registers, now: u64) -> Result<RecoveryState, Error> {
        self.bound(now)?;
        if matches!(self.phase, Phase::Done) {
            return self.state();
        }
        let Some(value) = self
            .transaction
            .as_mut()
            .ok_or(Error::Failed)?
            .poll(bus, now)?
        else {
            return Ok(RecoveryState::Pending);
        };
        let (phase, next) = match self.phase {
            Phase::Identity => {
                if value != 0x5640 {
                    return Err(Error::Identity);
                }
                (Phase::Idle, Transaction::read(BUSY, now))
            }
            Phase::Idle if value & 0x40 != 0 => (Phase::Idle, Transaction::read(BUSY, now)),
            Phase::Idle => (Phase::Before, Transaction::read(SPARE, now)),
            Phase::Before => {
                if self.release {
                    // Never erase a changed/foreign boot request.
                    if value != self.expected {
                        return Err(Error::Busy);
                    }
                    self.expected = value & !RECOVERY;
                } else {
                    if value & (RECOVERY_FIELD | FASTBOOT) != 0 {
                        return Err(Error::Busy);
                    }
                    self.expected = value | RECOVERY;
                }
                (Phase::Write, Transaction::write(SPARE, self.expected, now))
            }
            Phase::Write => (Phase::Trigger, Transaction::write(TRIGGER, 1, now)),
            Phase::Trigger => (Phase::Commit, Transaction::read(BUSY, now)),
            Phase::Commit if value & 0x40 != 0 => (Phase::Commit, Transaction::read(BUSY, now)),
            Phase::Commit => (Phase::After, Transaction::read(SPARE, now)),
            Phase::After => {
                if value != self.expected {
                    return Err(Error::Transport);
                }
                self.phase = Phase::Done;
                self.transaction = None;
                return self.state();
            }
            Phase::Done => return Err(Error::Failed),
        };
        self.phase = phase;
        self.transaction = Some(next);
        Ok(RecoveryState::Pending)
    }
}

const _: () = assert!(core::mem::size_of::<RecoveryGuard>() <= 128);
