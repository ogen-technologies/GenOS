//! Cold register snapshot with stable configuration and explicit fault history.
//! A register selector is emitted once and acknowledged before the next one.
use super::{Error, HZ};
use crate::charger_observation::Register;

const READS: [u8; 22] = [
    11, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 9, 10, 0, 1, 2, 3, 4, 5, 6, 7, 11,
];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Image {
    pub registers: [u8; 12],
    pub latched_fault: u8,
}
pub struct Snapshot {
    image: Image,
    cursor: u8,
    pending: bool,
    began: u64,
    last: u64,
    failure: Option<Error>,
}
impl Snapshot {
    pub const fn new(now: u64) -> Self {
        Self {
            image: Image {
                registers: [0; 12],
                latched_fault: 0,
            },
            cursor: 0,
            pending: false,
            began: now,
            last: now,
            failure: None,
        }
    }
    fn check(&mut self, now: u64) -> Result<(), Error> {
        if let Some(e) = self.failure {
            return Err(e);
        }
        if now.wrapping_sub(self.last) > i64::MAX as u64 {
            return Err(self.fail(Error::Time));
        }
        self.last = now;
        if now.wrapping_sub(self.began) >= HZ {
            return Err(self.fail(Error::Deadline));
        }
        Ok(())
    }
    fn fail(&mut self, e: Error) -> Error {
        self.image = Image {
            registers: [0; 12],
            latched_fault: 0,
        };
        self.failure = Some(e);
        e
    }
    pub fn next(&mut self, now: u64) -> Result<Option<Register>, Error> {
        self.check(now)?;
        if self.pending {
            return Ok(None);
        }
        let Some(&r) = READS.get(usize::from(self.cursor)) else {
            return Ok(None);
        };
        self.pending = true;
        Register::try_from(r)
            .map(Some)
            .map_err(|_| self.fail(Error::Protocol))
    }
    pub fn accept(&mut self, value: Result<u8, Error>, now: u64) -> Result<Option<Image>, Error> {
        self.check(now)?;
        if !self.pending {
            return Err(self.fail(Error::Protocol));
        }
        self.pending = false;
        let value = value.map_err(|e| self.fail(e))?;
        let reg = usize::from(READS[usize::from(self.cursor)]);
        if self.cursor >= 13 {
            if value != self.image.registers[reg] {
                return Err(self.fail(Error::Readback));
            }
        } else if self.cursor == 10 {
            self.image.latched_fault = value;
        } else {
            self.image.registers[reg] = value;
        }
        self.cursor += 1;
        Ok((usize::from(self.cursor) == READS.len()).then_some(self.image))
    }
}
const _: () = assert!(core::mem::size_of::<Snapshot>() <= 48);
