//! Nonblocking execution of one validated short JM sequence.
//! Descriptors, AS and power are owned by the caller throughout execution.
//! Finished jobs still require cache publication before any pixel reuse.
use super::{
    dma::Completion,
    job::Job,
    job_event::Slot,
    memory::{Error, Registers},
    scene::packets::Pass,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Prepare,
    Running,
    Complete,
    Faulted,
}

pub struct Batch {
    jobs: [Option<Job>; 3],
    len: usize,
    cursor: usize,
    submitted: u8,
    completed: u8,
    quiescent: bool,
    state: State,
}
impl Batch {
    /// No hardware access. Only the same fixed heads accepted by Job can be
    /// encoded here; this is not a command buffer supplied by an application.
    pub fn new(jobs: [(Slot, u64); 3], first_chain: bool) -> Result<Self, Error> {
        Ok(Self::build(
            [
                Some(Job::new(jobs[0].0, jobs[0].1, 0, first_chain)?),
                Some(Job::new(jobs[1].0, jobs[1].1, 1, first_chain)?),
                Some(Job::new(jobs[2].0, jobs[2].1, 2, first_chain)?),
            ],
            3,
        ))
    }

    pub(super) fn for_pass(
        pass: Pass,
        fragment_chain: bool,
        vertex_chain: bool,
    ) -> Result<Self, Error> {
        let fragment = Job::for_pass(Slot::Fragment, pass, fragment_chain)?;
        if pass.geometry_head().is_some() {
            let vertex = Job::for_pass(Slot::Vertex, pass, vertex_chain)?;
            Ok(Self::build([Some(vertex), Some(fragment), None], 2))
        } else {
            Ok(Self::build([Some(fragment), None, None], 1))
        }
    }

    fn build(jobs: [Option<Job>; 3], len: usize) -> Self {
        Self {
            jobs,
            len,
            cursor: 0,
            submitted: 0,
            completed: 0,
            quiescent: true,
            state: State::Prepare,
        }
    }
    pub const fn preparing(&self) -> bool {
        matches!(self.state, State::Prepare)
    }
    pub fn slot(&self) -> Slot {
        self.jobs[self.cursor].as_ref().expect("active job").slot()
    }
    pub const fn submitted(&self) -> u8 {
        self.submitted
    }
    pub const fn completed(&self) -> u8 {
        self.completed
    }
    pub const fn quiescent(&self) -> bool {
        self.quiescent
    }

    /// One bounded step. Never starts a subsequent job in the call retiring
    /// its predecessor. The IRQ witness is separately armed and retired.
    pub fn poll(
        &mut self,
        bus: &mut impl Registers,
        witness: &mut impl Completion,
        now: u64,
    ) -> Result<bool, Error> {
        if self.state == State::Complete {
            return Ok(true);
        }
        if self.state == State::Faulted {
            return Err(Error::Precondition);
        }
        let result = self.step(bus, witness, now);
        if result.is_err() {
            self.state = State::Faulted;
        }
        result
    }
    fn step(
        &mut self,
        bus: &mut impl Registers,
        witness: &mut impl Completion,
        now: u64,
    ) -> Result<bool, Error> {
        let job = self.jobs[self.cursor].as_mut().ok_or(Error::Precondition)?;
        match self.state {
            State::Prepare => {
                job.prepare(bus)?;
                witness.arm_slot(job.slot())?;
                self.submitted += 1;
                self.quiescent = false; // preserve intent before uncertain START
                job.commit(bus, now)?;
                self.state = State::Running;
            }
            State::Running => {
                if !job.poll(bus, now)? || !witness.ready()? {
                    return Ok(false);
                }
                witness.retire()?;
                self.quiescent = !job.may_be_running();
                self.completed += 1;
                job.acknowledge(bus)?;
                if self.cursor == self.len - 1 {
                    self.state = State::Complete;
                } else {
                    self.cursor += 1;
                    self.state = State::Prepare;
                }
            }
            State::Complete | State::Faulted => return Err(Error::Precondition),
        }
        Ok(self.state == State::Complete)
    }
}
const _: () = assert!(core::mem::size_of::<Batch>() <= 160);
