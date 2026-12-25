//! Executes the ordered passes of a scene on the persistent address space.
//! CPU staging, the corresponding DMA bytes and all mapped resources remain
//! owned until the scene retires. No allocation or wait on the frame path.
use super::packets::{Encoded, Pass};
use crate::gpu::{
    batch::Batch,
    cache::{Access, Range},
    dma::Completion,
    frame::{Frame, Published},
    memory::Error,
};
use gen_graphics::submission::FrameLease;

const COUNTER_HZ: u64 = 13_000_000;
const SCENE_DEADLINE: u64 = COUNTER_HZ / 2;

/// Kept by the hardware owner across frames. The chain flag alternates for
/// each slot independently, including when a clear pass only uses fragment.
pub struct ChainFlags {
    fragment: bool,
    vertex: bool,
}

impl Default for ChainFlags {
    fn default() -> Self {
        Self {
            fragment: true,
            vertex: true,
        }
    }
}

impl ChainFlags {
    fn retire(&mut self, pass: Pass) {
        self.fragment = !self.fragment;
        if pass.geometry_head().is_some() {
            self.vertex = !self.vertex;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Working,
    Rendered,
    Revoked,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Active,
    Rendered,
    Delivered,
    Revoked,
    Retired,
    Faulted,
}

pub struct Run<'a> {
    encoded: Encoded<'a>,
    flags: &'a mut ChainFlags,
    runner: Runner,
}

// The display driver owns the fixed pass storage next to the execution state.
// Only the public diagnostic wrapper needs to hold a borrow between polls.
pub(super) struct Runner {
    frame: Frame,
    pass: usize,
    lease: FrameLease,
    began: u64,
    last_tick: u64,
    revoke: bool,
    state: State,
}

impl<'a> Run<'a> {
    /// The BSP must have published exactly these packets to the exclusive
    /// scene AS, with the leased output bound as OUTPUT and display readers
    /// excluded. A fault retains that AS and every referenced page until the
    /// BSP proves quiescence. Dropping this state does not prove quiescence.
    pub fn new(
        encoded: Encoded<'a>,
        lease: FrameLease,
        flags: &'a mut ChainFlags,
        now: u64,
        counter_hz: u64,
    ) -> Result<Self, Error> {
        if counter_hz != COUNTER_HZ || encoded.epoch() != lease.token.epoch {
            return Err(Error::Precondition);
        }
        let runner = Runner::new(encoded.passes(), lease, flags, now)?;
        Ok(Self {
            encoded,
            flags,
            runner,
        })
    }

    pub fn revoke(&mut self) {
        self.runner.revoke();
    }

    pub fn poll(
        &mut self,
        bus: &mut impl Access,
        witness: &mut impl Completion,
        now: u64,
    ) -> Result<Progress, Error> {
        self.runner
            .poll(self.encoded.passes(), self.flags, bus, witness, now)
    }

    pub fn take_published(&mut self) -> Option<Published> {
        self.runner.take_published()
    }

    pub fn take_retired(&mut self) -> Option<FrameLease> {
        self.runner.take_retired()
    }
}

impl Runner {
    pub(super) fn new(
        passes: &[Pass],
        lease: FrameLease,
        flags: &ChainFlags,
        now: u64,
    ) -> Result<Self, Error> {
        let first = passes.first().copied().ok_or(Error::Precondition)?;
        Ok(Self {
            frame: Self::frame(first, lease, flags)?,
            pass: 0,
            lease,
            began: now,
            last_tick: now,
            revoke: false,
            state: State::Active,
        })
    }

    fn frame(pass: Pass, lease: FrameLease, flags: &ChainFlags) -> Result<Frame, Error> {
        let batch = Batch::for_pass(pass, flags.fragment, flags.vertex)?;
        Frame::from_batch(lease, batch, Range::Scene)
    }

    /// Prevent scanout of this scene. If a pass has started, retire it fully
    /// before releasing any bytes, then skip the remaining passes. Revocation
    /// of the current display reader belongs to the presenter.
    pub(super) fn revoke(&mut self) {
        self.revoke = true;
        if self.state == State::Rendered {
            self.state = State::Revoked;
        }
    }

    /// One job/cache step. A new pass cannot begin in the call that retires
    /// its predecessor. The same deadline covers the whole scene.
    pub(super) fn pass(&self) -> usize {
        self.pass
    }

    pub(super) fn poll(
        &mut self,
        passes: &[Pass],
        flags: &mut ChainFlags,
        bus: &mut impl Access,
        witness: &mut impl Completion,
        now: u64,
    ) -> Result<Progress, Error> {
        match self.state {
            State::Faulted => return Err(Error::Precondition),
            State::Rendered | State::Delivered => return Ok(Progress::Rendered),
            State::Revoked | State::Retired => return Ok(Progress::Revoked),
            State::Active => {}
        }
        let result = self.step(passes, flags, bus, witness, now);
        if result.is_err() {
            self.state = State::Faulted;
        }
        result
    }

    fn step(
        &mut self,
        passes: &[Pass],
        flags: &mut ChainFlags,
        bus: &mut impl Access,
        witness: &mut impl Completion,
        now: u64,
    ) -> Result<Progress, Error> {
        if now < self.last_tick {
            return Err(Error::Clock);
        }
        if now - self.began >= SCENE_DEADLINE {
            return Err(Error::Timeout);
        }
        self.last_tick = now;
        if self.revoke && self.frame.submitted() == 0 {
            self.state = State::Revoked;
            return Ok(Progress::Revoked);
        }
        if !self.frame.poll(bus, witness, now)? {
            return Ok(Progress::Working);
        }
        flags.retire(*passes.get(self.pass).ok_or(Error::Precondition)?);
        if self.revoke {
            self.state = State::Revoked;
            return Ok(Progress::Revoked);
        }
        let Some(next) = passes.get(self.pass + 1).copied() else {
            self.state = State::Rendered;
            return Ok(Progress::Rendered);
        };
        self.pass += 1;
        self.frame = Self::frame(next, self.lease, flags)?;
        Ok(Progress::Working)
    }

    /// Available only once, after all passes and both final fences.
    pub(super) fn take_published(&mut self) -> Option<Published> {
        if self.state != State::Rendered {
            return None;
        }
        let frame = self.frame.take_published()?;
        self.state = State::Delivered;
        Some(frame)
    }

    /// A revoked output was never submitted to the presenter. Its rendering
    /// is retired, including any pass that had already begun.
    pub(super) fn take_retired(&mut self) -> Option<FrameLease> {
        if self.state != State::Revoked {
            return None;
        }
        self.state = State::Retired;
        Some(self.lease)
    }
}
