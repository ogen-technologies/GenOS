//! Private nonblocking WACS2 transaction, for typed PMIC owners only.
//! No public arbitrary-address or regulator writer is exposed.
use super::{CLEAR_VALID, COMMAND, Error, INITIALIZED, Registers, STATUS};

#[derive(Clone, Copy)]
enum Phase {
    Idle(bool),
    Reply,
    Drained,
    Done,
}
pub(super) struct Transaction {
    command: u32,
    read: bool,
    phase: Phase,
    began: u64,
    last: u64,
    value: u16,
    polls: u16,
    failed: Option<Error>,
}
impl Transaction {
    pub(super) fn read(address: u16, now: u64) -> Self {
        Self::new(u32::from(address >> 1) << 16, true, now)
    }
    pub(super) fn write(address: u16, value: u16, now: u64) -> Self {
        Self::new(
            1 << 31 | u32::from(address >> 1) << 16 | u32::from(value),
            false,
            now,
        )
    }
    fn new(command: u32, read: bool, now: u64) -> Self {
        Self {
            command,
            read,
            phase: Phase::Idle(false),
            began: now,
            last: now,
            value: 0,
            polls: 0,
            failed: None,
        }
    }
    /// One WACS2 status sample and at most one command/ack per call.
    pub(super) fn poll(&mut self, r: &mut impl Registers, now: u64) -> Result<Option<u16>, Error> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        let result = self.step(r, now);
        if let Err(error) = result {
            self.failed = Some(error);
        }
        result
    }
    fn step(&mut self, r: &mut impl Registers, now: u64) -> Result<Option<u16>, Error> {
        if now.wrapping_sub(self.last) > i64::MAX as u64 {
            return Err(Error::Invalid);
        }
        self.last = now;
        if matches!(self.phase, Phase::Done) {
            return Ok(Some(self.value));
        }
        self.polls += 1;
        if self.polls > 4096 || now.wrapping_sub(self.began) >= 13_000_000 / 50 {
            return Err(Error::Timeout);
        }
        let value = r.read(STATUS)?;
        if value == u32::MAX || value & INITIALIZED == 0 {
            return Err(Error::Unavailable);
        }
        match (self.phase, value >> 16 & 7) {
            (Phase::Idle(_), 0) => {
                r.write(COMMAND, self.command)?;
                self.phase = if self.read {
                    Phase::Reply
                } else {
                    Phase::Drained
                };
            }
            (Phase::Idle(false), 6) => {
                r.write(CLEAR_VALID, 1)?;
                self.phase = Phase::Idle(true);
            }
            (Phase::Reply, 6) => {
                self.value = value as u16;
                r.write(CLEAR_VALID, 1)?;
                self.phase = Phase::Drained;
            }
            (Phase::Drained, 0) => {
                self.phase = Phase::Done;
                return Ok(Some(self.value));
            }
            (Phase::Idle(_), 2 | 4) | (Phase::Reply, 0 | 2 | 4) | (Phase::Drained, 2 | 4) => {}
            _ => return Err(Error::Busy),
        }
        Ok(None)
    }
}
