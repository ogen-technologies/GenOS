//! RFC 3261/6026 server transaction timers and retransmission decisions.
//! The caller retains the exact cached response bytes; one request causes one
//! application action, independent of transport duplicates. A dialog-level ACK
//! must be verified by Dialog before `acknowledged_success` is called.
use crate::{
    Error,
    sip::{Message, Method, Transport},
    transaction::Key,
};
const T1: u64 = 500;
const T2: u64 = 4000;
const T4: u64 = 5000;
const TIMEOUT: u64 = 64 * T1;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Trying,
    Proceeding,
    Completed,
    Accepted,
    Confirmed,
    Terminated,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    None,
    Retransmit,
    Terminated,
    NoAck,
    ApplicationTimeout,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cancel {
    BeforeFinal,
    AfterFinal,
}
pub struct Transaction {
    key: Key,
    generation: u64,
    transport: Transport,
    state: State,
    now: u64,
    deadline: u64,
    next: Option<u64>,
    interval: u64,
    cached: bool,
}
impl Transaction {
    pub fn received(
        key: Key,
        generation: u64,
        transport: Transport,
        now: u64,
        application_deadline: u64,
    ) -> Result<Self, Error> {
        if generation == 0 {
            return Err(Error::Stale);
        }
        if matches!(key.method, Method::Ack) {
            return Err(Error::Unsupported);
        }
        if application_deadline <= now {
            return Err(Error::Expired);
        }
        Ok(Self {
            state: if key.method == Method::Invite {
                State::Proceeding
            } else {
                State::Trying
            },
            key,
            generation,
            transport,
            now,
            deadline: application_deadline,
            next: None,
            interval: T1,
            cached: false,
        })
    }
    pub const fn state(&self) -> State {
        self.state
    }
    pub fn deadline(&self) -> Option<u64> {
        if self.state == State::Terminated {
            None
        } else {
            Some(self.next.map_or(self.deadline, |v| v.min(self.deadline)))
        }
    }
    fn check(&mut self, generation: u64, now: u64) -> Result<(), Error> {
        if generation != self.generation || generation == 0 {
            return Err(Error::Stale);
        }
        if now < self.now {
            self.revoke();
            return Err(Error::ClockRollback);
        }
        self.now = now;
        Ok(())
    }
    /// Call after the first response is accepted by transport. Duplicate sends
    /// must replay its bytes; they cannot extend any deadline.
    pub fn sent(&mut self, generation: u64, now: u64, status: u16) -> Result<(), Error> {
        self.check(generation, now)?;
        if !matches!(self.state, State::Trying | State::Proceeding) {
            return Err(Error::Stale);
        }
        if now >= self.deadline {
            return Err(Error::Expired);
        }
        if !(100..=699).contains(&status) {
            return Err(Error::Syntax);
        }
        self.cached = true;
        if status < 200 {
            self.state = State::Proceeding;
            return Ok(());
        }
        self.deadline = now.checked_add(TIMEOUT).ok_or(Error::Exhausted)?;
        if self.key.method == Method::Invite {
            self.state = if status < 300 {
                State::Accepted
            } else {
                State::Completed
            };
            if status < 300 || self.transport == Transport::Datagram {
                self.next = Some(now.checked_add(T1).ok_or(Error::Exhausted)?);
            }
        } else {
            self.state = State::Completed;
            if self.transport == Transport::Stream {
                self.deadline = now;
            }
        }
        Ok(())
    }
    pub fn duplicate(
        &mut self,
        generation: u64,
        now: u64,
        request: &Message<'_>,
    ) -> Result<Action, Error> {
        self.check(generation, now)?;
        if !matches!(request.start, crate::sip::StartLine::Request { .. })
            || !self.key.matches(request)?
        {
            return Err(Error::Stale);
        }
        if now >= self.deadline {
            return self.poll(generation, now);
        }
        if matches!(self.state, State::Confirmed | State::Terminated) {
            return Ok(Action::None);
        }
        Ok(if self.cached {
            Action::Retransmit
        } else {
            Action::None
        })
    }
    pub fn cancel(
        &mut self,
        generation: u64,
        now: u64,
        request: &Message<'_>,
    ) -> Result<Cancel, Error> {
        self.check(generation, now)?;
        if self.key.method != Method::Invite
            || !matches!(
                request.start,
                crate::sip::StartLine::Request {
                    method: Method::Cancel,
                    ..
                }
            )
        {
            return Err(Error::Stale);
        }
        let mut cancel = self.key.clone();
        cancel.method = Method::Cancel;
        if !cancel.matches(request)? {
            return Err(Error::Stale);
        }
        Ok(if matches!(self.state, State::Trying | State::Proceeding) {
            Cancel::BeforeFinal
        } else {
            Cancel::AfterFinal
        })
    }
    /// Non-2xx ACK belongs to the INVITE transaction and retains its branch.
    pub fn ack_failure(
        &mut self,
        generation: u64,
        now: u64,
        request: &Message<'_>,
    ) -> Result<(), Error> {
        self.check(generation, now)?;
        if now >= self.deadline {
            return Err(Error::Expired);
        }
        if self.key.method != Method::Invite
            || !matches!(self.state, State::Completed | State::Confirmed)
            || !matches!(
                request.start,
                crate::sip::StartLine::Request {
                    method: Method::Ack,
                    ..
                }
            )
        {
            return Err(Error::Stale);
        }
        let mut ack = self.key.clone();
        ack.method = Method::Ack;
        if !ack.matches(request)? {
            return Err(Error::Stale);
        }
        if self.state == State::Confirmed {
            return Ok(());
        }
        self.state = State::Confirmed;
        self.next = None;
        self.deadline = if self.transport == Transport::Datagram {
            now.checked_add(T4).ok_or(Error::Exhausted)?
        } else {
            now
        };
        Ok(())
    }
    /// Trusted dialog owner calls this only after validating Call-ID and both
    /// tags and the INVITE CSeq of the 2xx ACK. There is no public auth boolean.
    pub fn acknowledged_success(&mut self, generation: u64, now: u64) -> Result<(), Error> {
        self.check(generation, now)?;
        if now >= self.deadline {
            return Err(Error::Expired);
        }
        if self.state != State::Accepted {
            return Err(Error::Stale);
        }
        self.next = None;
        // Keep RFC6026 Accepted until Timer L to absorb duplicate INVITEs.
        Ok(())
    }
    pub fn poll(&mut self, generation: u64, now: u64) -> Result<Action, Error> {
        self.check(generation, now)?;
        if self.state == State::Terminated {
            return Ok(Action::None);
        }
        if now >= self.deadline {
            let action = match self.state {
                State::Trying | State::Proceeding => Action::ApplicationTimeout,
                State::Accepted if self.next.is_some() => Action::NoAck,
                State::Completed if self.key.method == Method::Invite => Action::NoAck,
                _ => Action::Terminated,
            };
            self.key.clear();
            self.state = State::Terminated;
            self.next = None;
            return Ok(action);
        }
        if self.next.is_some_and(|at| now >= at) {
            self.interval = self.interval.saturating_mul(2).min(T2);
            self.next = Some(now.checked_add(self.interval).ok_or(Error::Exhausted)?);
            return Ok(Action::Retransmit);
        }
        Ok(Action::None)
    }
    pub fn revoke(&mut self) {
        self.key.clear();
        self.state = State::Terminated;
        self.generation = 0;
        self.next = None;
    }
}
