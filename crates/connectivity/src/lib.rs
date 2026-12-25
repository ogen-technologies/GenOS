//! Bounded connectivity owners, independent of hardware and presentation.
#![no_std]
#![forbid(unsafe_code)]

pub mod bluetooth;
pub mod coordination;
pub mod descriptors;
pub mod mtp;
pub mod ncm;
pub mod usb;
pub mod wifi;
pub mod wire;

pub use gen_hal::connectivity::{Failure, Operation};

/// Time is supplied by the supervisor in monotonic microseconds.
pub const MAX_OPERATION_US: u64 = 120_000_000;
pub const MAX_POLL_EVENTS: usize = 32;

pub use gen_hal::connectivity::{Pending, Phase, Status};

struct Control {
    status: Status,
    serial: u64,
    exhausted: bool,
}
impl Control {
    const fn new(present: bool) -> Self {
        Self {
            status: Status::new(present),
            serial: 0,
            exhausted: false,
        }
    }
    fn prepare(&mut self, now_us: u64, deadline_us: u64) -> Result<Pending, Failure> {
        if self.status.phase == Phase::Unavailable {
            return Err(Failure::Unavailable);
        }
        if !self.status.authorized {
            return Err(Failure::Denied);
        }
        if self.exhausted {
            return Err(Failure::Capacity);
        }
        if self.status.pending.is_some() {
            return Err(Failure::Busy);
        }
        if deadline_us <= now_us || deadline_us - now_us > MAX_OPERATION_US {
            return Err(Failure::Invalid);
        }
        self.serial = self.serial.checked_add(1).ok_or(Failure::Capacity)?;
        Ok(Pending {
            operation: Operation {
                id: self.serial,
                generation: self.status.generation,
            },
            deadline_us,
        })
    }
    fn accepted(&mut self, pending: Pending, phase: Phase) {
        self.status.pending = Some(pending);
        self.status.phase = phase;
        self.status.last_error = None;
        self.status.changed();
    }
    fn accepts(&self, operation: Operation, now_us: u64) -> bool {
        !self.exhausted
            && operation.generation == self.status.generation
            && self
                .status
                .pending
                .is_some_and(|p| p.operation == operation && now_us < p.deadline_us)
    }
    fn unsolicited(&self, operation: Operation) -> bool {
        !self.exhausted && operation.generation == self.status.generation && operation.id == 0
    }
    fn complete(&mut self, phase: Phase) {
        self.status.pending = None;
        self.status.phase = phase;
        self.status.changed();
    }
    fn fail(&mut self, failure: Failure) {
        self.status.last_error = Some(failure);
        self.complete(Phase::Failed(failure));
    }
    fn revoke(&mut self) -> u64 {
        self.status.generation = match self.status.generation.checked_add(1) {
            Some(next) => next,
            None => {
                self.exhausted = true;
                self.status.generation
            }
        };
        self.status.pending = None;
        self.status.phase = if self.status.phase == Phase::Unavailable {
            Phase::Unavailable
        } else {
            Phase::Revoking
        };
        self.status.changed();
        self.status.generation
    }
    fn set_authorized(&mut self, value: bool) {
        if self.status.authorized != value {
            self.status.authorized = value;
            self.status.changed();
        }
    }
    fn expired(&self, now_us: u64) -> bool {
        self.status.pending.is_some_and(|p| now_us >= p.deadline_us)
    }
}
