//! One rendered frame inside a persistent, exclusively owned GPU address space.
//! The command arena cannot be reused and the display cannot consume its output
//! until all jobs AND both memory fences complete. No wait, allocation or IRQ
//! configuration here. Scanout reader retirement remains a separate proof.
use super::{
    batch::Batch,
    cache::{Access, Range, Sync},
    dma::Completion,
    job_event::Slot,
    memory::Error,
};
use gen_graphics::submission::{FrameLease, OUTPUTS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Jobs,
    Drain,
    Clean,
    Published,
    Taken,
    Faulted,
}

/// Consumed by the presenter. Construction is private: a JM DONE bit or a
/// forged frame number alone cannot stand in for cache publication.
#[derive(Debug)]
pub struct Published {
    lease: FrameLease,
}
impl Published {
    pub const fn lease(&self) -> FrameLease {
        self.lease
    }
}

pub struct Frame {
    batch: Batch,
    sync: Option<Sync>,
    lease: FrameLease,
    range: Range,
    state: State,
    last_tick: Option<u64>,
}
impl Frame {
    /// The caller validated/encoded descriptors and owns their AS and all
    /// referenced pages. This only validates lifecycle inputs; it grants no
    /// mapping authority and does not submit any work.
    pub fn new(
        lease: FrameLease,
        jobs: [(Slot, u64); 3],
        first_chain: bool,
        range: Range,
    ) -> Result<Self, Error> {
        Self::from_batch(lease, Batch::new(jobs, first_chain)?, range)
    }

    pub(super) fn from_batch(lease: FrameLease, batch: Batch, range: Range) -> Result<Self, Error> {
        if lease.output >= OUTPUTS || lease.token.generation == 0 || lease.token.sequence == 0 {
            return Err(Error::Precondition);
        }
        Ok(Self {
            batch,
            sync: None,
            lease,
            range,
            state: State::Jobs,
            last_tick: None,
        })
    }
    pub const fn lease(&self) -> FrameLease {
        self.lease
    }
    pub const fn submitted(&self) -> u8 {
        self.batch.submitted()
    }
    pub const fn completed_jobs(&self) -> u8 {
        self.batch.completed()
    }
    /// Only a JM quiescence fact; never permission to overwrite descriptors or
    /// pixels while publication/scanout retirement may remain outstanding.
    pub const fn jobs_quiescent(&self) -> bool {
        self.batch.quiescent()
    }
    pub const fn published(&self) -> bool {
        matches!(self.state, State::Published | State::Taken)
    }
    pub const fn faulted(&self) -> bool {
        matches!(self.state, State::Faulted)
    }
    /// Advance one dependency only. Cache operations are not started in the
    /// same call which retires a job or the preceding cache operation.
    pub fn poll(
        &mut self,
        bus: &mut impl Access,
        witness: &mut impl Completion,
        now: u64,
    ) -> Result<bool, Error> {
        if self.faulted() {
            return Err(Error::Precondition);
        }
        if self.published() {
            return Ok(true);
        }
        let result = self.step(bus, witness, now);
        if result.is_err() {
            self.state = State::Faulted;
        }
        result
    }
    fn step(
        &mut self,
        bus: &mut impl Access,
        witness: &mut impl Completion,
        now: u64,
    ) -> Result<bool, Error> {
        if self.last_tick.is_some_and(|last| now < last) {
            return Err(Error::Clock);
        }
        self.last_tick = Some(now);
        match self.state {
            State::Jobs => {
                if self.batch.poll(bus, witness, now)? {
                    self.sync = Some(Sync::drain(self.range, now));
                    self.state = State::Drain;
                }
            }
            State::Drain => {
                if self
                    .sync
                    .as_mut()
                    .ok_or(Error::Precondition)?
                    .poll(bus, now)?
                {
                    self.sync = Some(Sync::clean(now));
                    self.state = State::Clean;
                }
            }
            State::Clean => {
                if self
                    .sync
                    .as_mut()
                    .ok_or(Error::Precondition)?
                    .poll(bus, now)?
                {
                    self.state = State::Published;
                }
            }
            _ => return Err(Error::Precondition),
        }
        Ok(self.published())
    }
    /// Deliver exactly once, including if the frame was invalidated meanwhile.
    /// The presenter compares its generation/epoch before any display write.
    pub fn take_published(&mut self) -> Option<Published> {
        if self.state != State::Published {
            return None;
        }
        self.state = State::Taken;
        Some(Published { lease: self.lease })
    }
}
const _: () = assert!(core::mem::size_of::<Frame>() <= 256);
