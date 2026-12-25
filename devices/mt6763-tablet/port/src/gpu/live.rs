//! Persistent command/AS owner. Startup and final teardown are boot/service
//! operations; begin/poll/take never wait. Fixed public descriptors only until
//! the complete private-epoch and scene encoder are qualified on this board.
use super::{
    arena::Memory,
    cache::Range,
    dma::{self, Report},
    dma_image::Image,
    frame::{Frame, Published},
    memory::{Error, Registers, Run},
    power::Counter,
    stream_image,
};
use gen_graphics::submission::FrameLease;

pub struct Session<'a, 'm, B: Registers, C: Counter, M: Memory> {
    run: Run<'a, B, C>,
    image: &'a mut Image<'m, M>,
    status: Report,
    frame: Option<Frame>,
    generation: u64,
    epoch: u64,
    last_sequence: u64,
    last_tick: Option<u64>,
    opened: bool,
    faulted: bool,
}
impl<'a, 'm, B: Registers, C: Counter, M: Memory> Session<'a, 'm, B, C, M> {
    pub fn new(
        bus: &'a mut B,
        clock: &'a mut C,
        image: &'a mut Image<'m, M>,
        generation: u64,
    ) -> Self {
        Self {
            run: Run::for_stream(bus, clock),
            image,
            status: Report::denied(),
            frame: None,
            generation,
            epoch: 0,
            last_sequence: 0,
            last_tick: None,
            opened: false,
            faulted: false,
        }
    }
    /// Bounded cold admission. Caller has initialized and owns all six output
    /// tables. Preserve this Session on failure and call close; no Drop frees
    /// memory, switches the display, or cuts a rail after uncertain DMA.
    pub fn open(&mut self, hz: u64) -> Result<(), Error> {
        if self.opened || self.faulted || self.generation == 0 || hz != 13_000_000 {
            return Err(Error::Precondition);
        }
        let result = self
            .image
            .prepare_stream()
            .map_err(|_| Error::Memory)
            .and_then(|()| dma::activate(&mut self.run, &mut self.status));
        self.faulted = result.is_err();
        self.opened = result.is_ok();
        result
    }
    pub fn now(&mut self) -> u64 {
        self.run.now()
    }
    pub fn available(&self) -> bool {
        self.opened && !self.faulted && self.frame.is_none()
    }
    /// `writable` comes from the display owner. FrameQueue supplied the lease;
    /// neither this owner nor the physical presenter allocate a parallel queue.
    pub fn begin(&mut self, lease: FrameLease, writable: u8) -> Result<(), Error> {
        if !self.available()
            || lease.output >= 3
            || writable & !7 != 0
            || writable & (1 << lease.output) == 0
            || lease.token.generation != self.generation
            || lease.token.epoch != self.epoch
            || lease.token.sequence <= self.last_sequence
        {
            return Err(Error::Precondition);
        }
        let frame = Frame::new(
            lease,
            core::array::from_fn(|i| self.image.job(i)),
            lease.token.sequence & 1 != 0,
            Range::Stream,
        )?;
        self.frame = Some(frame); // retain lease before any descriptor write
        self.last_sequence = lease.token.sequence;
        if self
            .image
            .stream_commands(lease.output, stream_image::colors(lease.token.sequence))
            .is_err()
        {
            self.faulted = true;
            return Err(Error::Memory);
        }
        Ok(())
    }
    /// One job/cache step; no action on an idle owner. The caller schedules the
    /// next step from IRQ/deadline, never from a draw callback or interrupt.
    pub fn poll(&mut self, witness: &mut impl dma::Completion, now: u64) -> Result<bool, Error> {
        if self.faulted || !self.opened {
            return Err(Error::Precondition);
        }
        let Some(frame) = self.frame.as_mut() else {
            return Ok(false);
        };
        if self.last_tick.is_some_and(|last| now < last) {
            self.faulted = true;
            return Err(Error::Clock);
        }
        self.last_tick = Some(now);
        let result = frame.poll(&mut self.run, witness, now);
        self.status.submitted = frame.submitted();
        self.status.completed = frame.completed_jobs();
        self.status.quiescent = frame.jobs_quiescent();
        if result.is_err() {
            self.faulted = true;
        }
        result
    }
    /// Public boot qualification only. Still checks hardware DONE/state/faults;
    /// deliberately does not claim CPU job-IRQ delivery or runtime cadence.
    pub fn poll_public(&mut self, now: u64) -> Result<bool, Error> {
        self.poll(&mut dma::Polled, now)
    }
    /// Command memory can be reused after publication, while scanout owns its
    /// separate output. The next lease must exclude that physical reader.
    pub fn take_published(&mut self) -> Option<Published> {
        if self.faulted {
            return None;
        }
        let published = self.frame.as_mut()?.take_published()?;
        self.frame = None;
        Some(published)
    }
    /// Revoke before subsequent work, including while a job remains in flight.
    /// An old completion must still be retired but cannot display in this epoch.
    /// Private clearing is deliberately not authorized by this public session.
    pub fn invalidate(&mut self, epoch: u64) -> Result<(), Error> {
        if epoch <= self.epoch {
            return Err(Error::Precondition);
        }
        self.epoch = epoch;
        Ok(())
    }
    pub fn verify_commands(&mut self) -> Result<(), Error> {
        if !self.opened || self.faulted || self.frame.is_some() || self.status.completed != 3 {
            return Err(Error::Precondition);
        }
        self.image.verify(3).map_err(|_| {
            self.faulted = true;
            Error::Memory
        })
    }
    /// Explicit final service/boot teardown, never a frame-loop operation.
    /// DMA stop cannot be inferred from a dropped/failed frame or issued reset.
    pub fn close(&mut self) -> Result<(), Error> {
        self.opened = false;
        self.faulted = true;
        dma::close(&mut self.run, &mut self.status)
    }
    pub fn safe_to_close(&self) -> bool {
        self.status.safe_to_close()
    }
    pub fn last_io(&self) -> (u32, u32) {
        (
            self.run.last.map_or(0, |r| r.address() as u32),
            self.run.value,
        )
    }
}
