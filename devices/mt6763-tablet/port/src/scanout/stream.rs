//! Persistent presentation ownership over the measured OVL transaction.
//!
//! No polling loop, allocation, GPU submission, pixel access or IRQ routing.
//! The compositor retains frame ownership; its renderer calls `submit` only
//! after GPU completion and cache publication. `Accepted` is ordered reader
//! retirement, never a physical presentation timestamp. The BSP keeps this
//! transport disabled in installed images until its native lifecycle is qualified.
use super::update::{Error, Progress, Receipt, Registers, Topology, UpdateLease};
use gen_graphics::submission::FrameLease;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    New,
    Priming,
    Switching,
    WaitingFrame,
    Frames,
    Idle,
    Stopping,
    Stopped,
    Restoring,
    RestoringFrames,
    Restored,
    Faulted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Completion {
    /// The public boot cover occupies output 2. Outputs 0/1 can now be rendered.
    Primed(Receipt),
    /// The previous reader is retired, and this lease is now the front buffer.
    Accepted { lease: FrameLease, receipt: Receipt },
    /// Display reads drained. GPU completion remains a separate requirement.
    Stopped,
    /// Explicit diagnostic/teardown return to the two inherited addresses.
    Restored(Receipt),
}

pub struct Stream {
    exchange: UpdateLease,
    pending: Option<FrameLease>,
    generation: u64,
    epoch: u64,
    last_sequence: u64,
    last_frame_at: u64,
    front_mask: u8,
    state: State,
    live: bool,
}

impl Stream {
    pub fn new(topology: Topology, budget_ticks: u64, generation: u64) -> Result<Self, Error> {
        if generation == 0 {
            return Err(Error::Ownership);
        }
        Ok(Self {
            exchange: UpdateLease::new(topology, budget_ticks)?,
            pending: None,
            generation,
            epoch: 0,
            last_sequence: 0,
            last_frame_at: 0,
            front_mask: 3,
            state: State::New,
            live: false,
        })
    }

    /// Continuous address publication after a fresh EOF; reader reclamation
    /// still waits for two further fresh EOFs. Stop/idle remains mandatory for
    /// erasure and revocation. An EOF is not a panel/vblank timestamp.
    pub fn new_live(topology: Topology, budget_ticks: u64, generation: u64) -> Result<Self, Error> {
        let mut stream = Self::new(topology, budget_ticks, generation)?;
        stream.live = true;
        Ok(stream)
    }

    fn fail<T>(&mut self, result: Result<T, Error>) -> Result<T, Error> {
        if result.is_err() {
            self.state = State::Faulted;
        }
        result
    }

    /// Called once, with output 2 already containing a fully published public
    /// cover. Until Primed, no output is available to the application renderer.
    pub fn prime(&mut self, bus: &mut impl Registers, now: u64) -> Result<(), Error> {
        if self.state != State::New {
            return Err(Error::Ownership);
        }
        let result = self
            .exchange
            .verify(bus)
            .and_then(|()| self.exchange.select_buffer(bus, 2, now));
        self.fail(result)?;
        self.state = State::Priming;
        Ok(())
    }

    /// Retain the two validated inherited readers. The first OS frame can
    /// use the third output without a separate boot-cover transaction.
    pub fn adopt(&mut self, bus: &mut impl Registers) -> Result<(), Error> {
        if self.state != State::New {
            return Err(Error::Ownership);
        }
        let result = self.exchange.verify(bus);
        self.fail(result)?;
        self.state = State::Idle;
        Ok(())
    }

    /// Cross-check against FrameQueue, not an alternative allocator. During
    /// uncertain/partial switches nothing can be reused. Render DMA may impose
    /// additional exclusions even after the display itself is stopped.
    pub const fn writable_mask(&self) -> u8 {
        match self.state {
            State::Idle => 7 & !self.front_mask,
            State::Stopped => 7,
            _ => 0,
        }
    }
    /// A renderer may use an unrelated output while a live address exchange
    /// retains BOTH its predecessor and successor. This never permits another
    /// address exchange: submit() still requires writable_mask()/Idle.
    pub const fn renderable_mask(&self) -> u8 {
        match self.state {
            State::WaitingFrame | State::Frames if self.live => match self.pending {
                Some(lease) => 7 & !(self.front_mask | (1 << lease.output)),
                None => 0,
            },
            _ => self.writable_mask(),
        }
    }
    pub const fn epoch(&self) -> u64 {
        self.epoch
    }
    pub const fn faulted(&self) -> bool {
        matches!(self.state, State::Faulted)
    }
    pub const fn stopped(&self) -> bool {
        matches!(self.state, State::Stopped)
    }
    pub const fn busy(&self) -> bool {
        matches!(
            self.state,
            State::Priming
                | State::Switching
                | State::WaitingFrame
                | State::Frames
                | State::Stopping
                | State::Restoring
                | State::RestoringFrames
        )
    }
    /// The IRQ owner arms a fresh source only after a publication. This does
    /// not authorize an idle-period frame interrupt or a continuous wakeup.
    pub const fn awaiting_frames(&self) -> bool {
        matches!(
            self.state,
            State::WaitingFrame | State::Frames | State::RestoringFrames
        )
    }
    /// A render is ready but its address has not reached a fresh EOF yet.
    pub const fn publication_pending(&self) -> bool {
        matches!(self.state, State::WaitingFrame)
    }
    pub const fn boundary_publication(&self) -> bool {
        self.live
    }
    pub fn deadline(&self) -> Option<u64> {
        self.busy().then(|| self.exchange.deadline())
    }

    /// Accept only a current, rendered lease for a non-front owned output.
    /// Stale tokens and backpressure are rejected before any MMIO write.
    pub fn submit(
        &mut self,
        bus: &mut impl Registers,
        lease: FrameLease,
        now: u64,
    ) -> Result<(), Error> {
        if lease.output >= 3
            || self.writable_mask() & (1 << lease.output) == 0
            || lease.token.generation != self.generation
            || lease.token.epoch != self.epoch
            || lease.token.sequence <= self.last_sequence
        {
            return Err(Error::Ownership);
        }
        if now < self.last_frame_at {
            return self.fail(Err(Error::Clock));
        }
        self.pending = Some(lease); // retain before an uncertain hardware write
        self.last_sequence = lease.token.sequence;
        let live = self.live && self.state == State::Idle;
        let result = if live {
            self.exchange.wait_live_frame(now)
        } else {
            self.exchange.select_buffer(bus, lease.output, now)
        };
        self.fail(result)?;
        self.state = if live {
            State::WaitingFrame
        } else {
            State::Switching
        };
        if live {
            self.last_frame_at = now;
        }
        Ok(())
    }

    /// Native GPU path: consume its job + cache publication proof. The same
    /// generation, epoch, sequence and physical-reader checks still apply.
    pub fn submit_rendered(
        &mut self,
        bus: &mut impl Registers,
        frame: crate::gpu::frame::Published,
        now: u64,
    ) -> Result<(), Error> {
        self.submit(bus, frame.lease(), now)
    }

    /// One bounded maintenance step. The scheduler supplies its normal deadline;
    /// an idle stream does no register access and requires no periodic wakeup.
    pub fn poll(
        &mut self,
        bus: &mut impl Registers,
        now: u64,
    ) -> Result<Option<Completion>, Error> {
        match self.state {
            State::New | State::Idle | State::Stopped | State::Restored => return Ok(None),
            State::Faulted => return Err(Error::Ownership),
            _ => {}
        }
        let result = self.exchange.check_deadline(now);
        self.fail(result)?;
        if matches!(
            self.state,
            State::Priming | State::Switching | State::Stopping | State::Restoring
        ) {
            let result = self.exchange.poll_idle(bus, now);
            if !self.fail(result)? {
                return Ok(None);
            }
            if self.state == State::Stopping {
                self.state = State::Stopped;
                self.front_mask = 0;
                self.pending = None;
                return Ok(Some(Completion::Stopped));
            }
            let restoring = self.state == State::Restoring;
            let result = self.exchange.publish(bus, now);
            self.fail(result)?;
            self.last_frame_at = now;
            self.state = if restoring {
                State::RestoringFrames
            } else {
                State::Frames
            };
        }
        Ok(None)
    }

    /// IRQ owner delivers a freshly armed frame event with its counter tick.
    /// Old queued events cannot complete a new switch; errors always quarantine.
    pub fn frame(
        &mut self,
        bus: &mut impl Registers,
        raw: u32,
        at: u64,
    ) -> Result<Option<Completion>, Error> {
        if raw & super::frame_irq::ERRORS != 0 {
            return self.fail(Err(Error::Frame));
        }
        if self.state == State::WaitingFrame {
            if raw & super::frame_irq::FRAME_END == 0 || at <= self.last_frame_at {
                return Ok(None);
            }
            let lease = self.pending.ok_or(Error::Ownership)?;
            let result = self.exchange.select_buffer_live(bus, lease.output, at);
            self.fail(result)?;
            self.last_frame_at = at;
            self.state = State::Frames;
            // Publication just happened. This event cannot also acknowledge
            // the new address or authorize reuse of the predecessor.
            return Ok(None);
        }
        if !matches!(self.state, State::Frames | State::RestoringFrames) || at <= self.last_frame_at
        {
            return Ok(None);
        }
        let result = self.exchange.frame(bus, raw, at);
        let progress = self.fail(result)?;
        self.last_frame_at = at;
        match progress {
            Progress::Pending => Ok(None),
            Progress::Resumed(receipt) => {
                if self.state == State::RestoringFrames {
                    self.state = State::Restored;
                    self.pending = None;
                    self.front_mask = 3;
                    Ok(Some(Completion::Restored(receipt)))
                } else {
                    self.state = State::Idle;
                    if let Some(lease) = self.pending.take() {
                        self.front_mask = 1 << lease.output;
                        Ok(Some(Completion::Accepted { lease, receipt }))
                    } else {
                        self.front_mask = 4;
                        Ok(Some(Completion::Primed(receipt)))
                    }
                }
            }
        }
    }

    /// Stop after loss or before private erasure. No implicit retry/restart.
    /// A failure retains all outputs; a returned Stopped event proves display
    /// retirement only and cannot substitute for GPU DMA retirement.
    pub fn stop(&mut self, bus: &mut impl Registers, now: u64) -> Result<(), Error> {
        if matches!(
            self.state,
            State::New | State::Restored | State::Stopping | State::Stopped
        ) {
            return Err(Error::Ownership);
        }
        let result = self.exchange.stop_readers(bus, now);
        self.fail(result)?;
        self.state = State::Stopping;
        Ok(())
    }

    /// Revoke before touching hardware, even if the stop itself fails. The
    /// renderer must publish a new-epoch public cover and clear private pixels
    /// after both GPU/display retirement, before submitting again.
    pub fn invalidate(
        &mut self,
        bus: &mut impl Registers,
        epoch: u64,
        now: u64,
    ) -> Result<(), Error> {
        if epoch <= self.epoch {
            return Err(Error::Ownership);
        }
        self.epoch = epoch;
        if matches!(self.state, State::Stopping | State::Stopped) {
            return Ok(());
        }
        self.stop(bus, now)
    }

    /// Controlled diagnostic exit only. A production loss must stop instead;
    /// the inherited surfaces are not a private-content recovery authority.
    pub fn restore_original(&mut self, bus: &mut impl Registers, now: u64) -> Result<(), Error> {
        if matches!(self.state, State::New | State::Restored) {
            return Err(Error::Ownership);
        }
        let result = self.exchange.restore_addresses(bus, now);
        self.fail(result)?;
        self.state = State::Restoring;
        Ok(())
    }
}

const _: () = assert!(core::mem::size_of::<Stream>() <= 192);
