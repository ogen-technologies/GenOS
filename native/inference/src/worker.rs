//! One owner, one request and one bounded output. This is lifecycle machinery,
//! never evidence that a platform can preempt or execute a native model.
use crate::{Error, INPUT_BYTES, MAX_STEP_US, OUTPUT_BYTES};
use zeroize::Zeroize;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
    pub generation: u64,
    pub epoch: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Idle,
    Running,
    Suspended,
    Complete,
}
pub struct Worker {
    ticket: Option<Ticket>,
    generation: u64,
    phase: Phase,
    input: [u8; INPUT_BYTES],
    input_len: usize,
    output: [u8; OUTPUT_BYTES],
    output_len: usize,
    deadline: u64,
}
impl Default for Worker {
    fn default() -> Self {
        Self::new()
    }
}
impl Worker {
    pub const fn new() -> Self {
        Self {
            ticket: None,
            generation: 0,
            phase: Phase::Idle,
            input: [0; INPUT_BYTES],
            input_len: 0,
            output: [0; OUTPUT_BYTES],
            output_len: 0,
            deadline: 0,
        }
    }
    pub fn begin(&mut self, input: &[u8], epoch: u64) -> Result<Ticket, Error> {
        if self.ticket.is_some() {
            return Err(Error::Busy);
        }
        if input.is_empty()
            || input.len() > INPUT_BYTES
            || core::str::from_utf8(input).is_err()
            || epoch == 0
        {
            return Err(Error::Invalid);
        }
        let generation = self.generation.checked_add(1).ok_or(Error::Limit)?;
        self.clear();
        self.generation = generation;
        self.input[..input.len()].copy_from_slice(input);
        self.input_len = input.len();
        let ticket = Ticket { generation, epoch };
        self.ticket = Some(ticket);
        self.phase = Phase::Suspended;
        Ok(ticket)
    }
    fn check(&self, ticket: Ticket, epoch: u64) -> Result<(), Error> {
        if self.ticket != Some(ticket) || epoch != ticket.epoch {
            Err(Error::Revoked)
        } else {
            Ok(())
        }
    }
    pub fn resume(
        &mut self,
        ticket: Ticket,
        epoch: u64,
        now: u64,
        budget_us: u64,
    ) -> Result<u64, Error> {
        self.check(ticket, epoch)?;
        if self.phase != Phase::Suspended {
            return Err(Error::Busy);
        }
        if budget_us == 0 || budget_us > MAX_STEP_US {
            return Err(Error::Limit);
        }
        self.deadline = now.checked_add(budget_us).ok_or(Error::Limit)?;
        self.phase = Phase::Running;
        Ok(self.deadline)
    }
    pub fn suspend(&mut self, ticket: Ticket, epoch: u64) -> Result<(), Error> {
        self.check(ticket, epoch)?;
        if self.phase != Phase::Running {
            return Err(Error::Invalid);
        }
        self.phase = Phase::Suspended;
        self.deadline = 0;
        Ok(())
    }
    pub fn append(
        &mut self,
        ticket: Ticket,
        epoch: u64,
        now: u64,
        bytes: &[u8],
    ) -> Result<(), Error> {
        self.check(ticket, epoch)?;
        if self.phase != Phase::Running {
            return Err(Error::Invalid);
        }
        if now >= self.deadline {
            return Err(Error::Expired);
        }
        let end = self
            .output_len
            .checked_add(bytes.len())
            .ok_or(Error::Limit)?;
        if end > OUTPUT_BYTES {
            return Err(Error::Limit);
        }
        self.output[self.output_len..end].copy_from_slice(bytes);
        self.output_len = end;
        Ok(())
    }
    pub fn complete(&mut self, ticket: Ticket, epoch: u64, now: u64) -> Result<(), Error> {
        self.check(ticket, epoch)?;
        if self.phase != Phase::Running {
            return Err(Error::Invalid);
        }
        if now >= self.deadline {
            return Err(Error::Expired);
        }
        if core::str::from_utf8(&self.output[..self.output_len]).is_err() {
            return Err(Error::Invalid);
        }
        self.phase = Phase::Complete;
        self.input.zeroize();
        self.input_len = 0;
        Ok(())
    }
    pub fn result(&self, ticket: Ticket, epoch: u64) -> Result<&str, Error> {
        self.check(ticket, epoch)?;
        if self.phase != Phase::Complete {
            return Err(Error::Busy);
        }
        core::str::from_utf8(&self.output[..self.output_len]).map_err(|_| Error::Invalid)
    }
    pub fn input(&self, ticket: Ticket, epoch: u64) -> Result<&[u8], Error> {
        self.check(ticket, epoch)?;
        Ok(&self.input[..self.input_len])
    }
    pub fn phase(&self) -> Phase {
        self.phase
    }
    pub fn revoke(&mut self, epoch: u64) -> bool {
        if self.ticket.is_some_and(|ticket| ticket.epoch != epoch) {
            self.clear();
            true
        } else {
            false
        }
    }
    pub fn clear(&mut self) {
        self.input.zeroize();
        self.output.zeroize();
        self.input_len = 0;
        self.output_len = 0;
        self.ticket = None;
        self.deadline = 0;
        self.phase = Phase::Idle;
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_requires_live_ticket_and_completion_in_the_step() {
        let mut worker = Worker::new();
        let ticket = worker.begin(b"fixture", 1).unwrap();
        worker.resume(ticket, 1, 100, 5000).unwrap();
        worker.append(ticket, 1, 101, b"answer").unwrap();
        assert_eq!(worker.result(ticket, 1), Err(Error::Busy));
        worker.complete(ticket, 1, 102).unwrap();
        assert_eq!(worker.result(ticket, 1).unwrap(), "answer");
        assert!(worker.revoke(2));
        assert_eq!(worker.result(ticket, 2), Err(Error::Revoked));
        assert!(
            worker
                .input
                .iter()
                .chain(worker.output.iter())
                .all(|v| *v == 0)
        );
    }
    #[test]
    fn cancellation_and_generation_cannot_replay_an_old_request() {
        let mut worker = Worker::new();
        let old = worker.begin(b"first", 7).unwrap();
        worker.clear();
        let current = worker.begin(b"second", 7).unwrap();
        assert_ne!(old.generation, current.generation);
        assert_eq!(worker.resume(old, 7, 0, 1), Err(Error::Revoked));
        assert_eq!(worker.input(current, 7).unwrap(), b"second");
        assert_eq!(worker.resume(current, 8, 0, 1), Err(Error::Revoked));
    }
    #[test]
    fn each_resume_has_an_independent_bounded_deadline() {
        let mut worker = Worker::new();
        let ticket = worker.begin(b"fixture", 1).unwrap();
        assert_eq!(worker.resume(ticket, 1, 0, 5001), Err(Error::Limit));
        assert_eq!(worker.resume(ticket, 1, u64::MAX, 1), Err(Error::Limit));
        worker.resume(ticket, 1, 0, 5000).unwrap();
        assert_eq!(worker.append(ticket, 1, 5000, b"late"), Err(Error::Expired));
        assert_eq!(worker.complete(ticket, 1, 5000), Err(Error::Expired));
        worker.suspend(ticket, 1).unwrap();
        worker.resume(ticket, 1, 9000, 10).unwrap();
        worker.append(ticket, 1, 9001, b"ok").unwrap();
        worker.complete(ticket, 1, 9002).unwrap();
    }
    #[test]
    fn no_partial_or_invalid_text_is_published() {
        let mut worker = Worker::new();
        let ticket = worker.begin(b"fixture", 1).unwrap();
        worker.resume(ticket, 1, 0, 100).unwrap();
        worker.append(ticket, 1, 1, &[0xff]).unwrap();
        assert_eq!(worker.complete(ticket, 1, 2), Err(Error::Invalid));
        assert_eq!(worker.result(ticket, 1), Err(Error::Busy));
        worker.clear();
        assert_eq!(worker.begin(&[0xff], 1), Err(Error::Invalid));
    }
}
