//! Bounded stop / idle / address / restart transaction for the inherited OVL0.
//! No force-commit, shadow bank, mutex, clock, reset,
//! application pointer or private-surface retirement authority.
use super::{frame_irq, observation, path};

pub const FRAME_BYTES: u32 = 800 * 1280 * 4;
pub const BASE: u32 = 0x7f14_0000;
pub const SPARE: u32 = BASE + 2 * FRAME_BYTES;
pub const TRACE_RECORDS: usize = 8;
pub const ORIGINAL: [u32; 2] = [BASE, BASE + FRAME_BYTES];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Configuration = 0x50,
    Ownership,
    Transport,
    Timeout,
    Readback,
    Clock,
    NotIdle,
    Frame,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Register {
    DisplayEnable,
    InterruptEnable,
    InterruptStatus,
    ClockConfiguration,
    Enable,
    Request,
    Reset,
    Sof,
    Modules,
    Flow,
    Sources,
    Layer0,
    Layer3,
}
impl Register {
    pub const fn address(self) -> usize {
        match self {
            Self::DisplayEnable => 0x1400800c,
            Self::InterruptEnable => 0x14008004,
            Self::InterruptStatus => 0x14008008,
            Self::ClockConfiguration => 0x14016008,
            Self::Enable => 0x14016020,
            Self::Request => 0x14016024,
            Self::Reset => 0x14016028,
            Self::Sof => 0x1401602c,
            Self::Modules => 0x14016030,
            Self::Flow => 0x14008240,
            Self::Sources => 0x1400802c,
            Self::Layer0 => 0x14008f40,
            Self::Layer3 => 0x14008fa0,
        }
    }
    pub const fn writable(self, value: u32) -> bool {
        match self {
            Self::DisplayEnable => value <= 1,
            Self::InterruptStatus => value == 0,
            Self::Layer0 | Self::Layer3 => {
                value == BASE || value == BASE + FRAME_BYTES || value == SPARE
            }
            _ => false,
        }
    }
}
pub trait Registers {
    fn read(&mut self, register: Register) -> Result<u32, Error>;
    /// Ordered device write, with a completion barrier supplied by the BSP.
    fn write(&mut self, register: Register, value: u32) -> Result<(), Error>;
}

/// Closed validation of the measured path. This is deliberately board-specific;
/// unknown formats, translations, cropping and paths must be qualified first.
pub struct Topology {
    clock_configuration: u32,
}
impl Topology {
    pub fn validate(
        ovl: &observation::Observation,
        path: &path::Observation,
    ) -> Result<Self, Error> {
        let o = ovl.words();
        let p = path.words();
        if !ovl.repeat_equal()
            || path.changed() != 0
            || o[2] != 1
            || o[3] != ((1280 << 16) | 800)
            || o[4] != 0x01000001
            || o[5] != 9
            || o[7] != 0x21ff
            || o[8] != ((1280 << 16) | 800)
            || o[9] != 0
            || o[10] & 0xffff != 3200
            || o[11] != BASE
            || o[22] != 0x21ff
            || o[23] != o[8]
            || o[24] != 0
            || o[25] != o[10]
            || o[26] != BASE + FRAME_BYTES
            || p[0] != 2
            || p[1] != 2
            || p[4..10] != [0x101, 800, 1280, 0, 0, 0]
            || p[10] != 1
            || p[13..15] != [0, 3]
            || p[17] > 1
            || p[18..23] != [1, 0, 0, 0x41, 0x000fe601]
            || p[23..38].iter().any(|v| *v != 0)
        {
            return Err(Error::Configuration);
        }
        Ok(Self {
            clock_configuration: p[17],
        })
    }
}

/// Exact stock idle FSM, strengthened with all four documented RDMA-idle bits.
/// A stopped enable bit alone does not prove that outstanding reads drained.
pub const fn readers_idle(flow: u32) -> bool {
    matches!(flow & 0x3ff, 1 | 2) && flow & 0xf0000 == 0xf0000
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Unverified,
    Ready,
    WaitingFrame,
    Stopping,
    Quiescent,
    Frames,
    Complete,
    Restored,
    Faulted,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub flow: u32,
    pub idle_samples: u32,
    pub frames: u32,
    pub tick: u64,
    pub elapsed_ticks: u64,
    pub idle_ticks: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Pending,
    Resumed(Receipt),
}

/// Exclusive owner of the two public layers; IRQ mask/route belongs to the
/// enclosing Source lease. All steps are bounded and nonblocking. An error
/// latches until explicit restoration; a later good frame cannot hide it.
pub struct UpdateLease {
    state: State,
    started: u64,
    last_tick: u64,
    budget: u64,
    idle_tick: u64,
    idle_flow: u32,
    idle_samples: u32,
    target: [u32; 2],
    frames: u32,
    modified: bool,
    addresses_dirty: bool,
    restoring: bool,
    clock_configuration: u32,
}
impl UpdateLease {
    pub fn new(topology: Topology, budget_ticks: u64) -> Result<Self, Error> {
        if budget_ticks == 0 || budget_ticks > u32::MAX as u64 {
            return Err(Error::Clock);
        }
        Ok(Self {
            state: State::Unverified,
            started: 0,
            last_tick: 0,
            budget: budget_ticks,
            idle_tick: 0,
            idle_flow: 0,
            idle_samples: 0,
            target: ORIGINAL,
            frames: 0,
            modified: false,
            addresses_dirty: false,
            restoring: false,
            clock_configuration: topology.clock_configuration,
        })
    }
    pub const fn restoration_pending(&self) -> bool {
        self.modified
    }
    pub const fn safe(&self) -> bool {
        !self.modified
    }
    pub(super) const fn deadline(&self) -> u64 {
        self.started.saturating_add(self.budget)
    }
    fn latch<T>(&mut self, result: Result<T, Error>) -> Result<T, Error> {
        if result.is_err() {
            self.state = State::Faulted;
        }
        result
    }
    fn configuration(&self, bus: &mut impl Registers) -> Result<(), Error> {
        for (register, value) in [
            (Register::InterruptEnable, 0),
            (Register::ClockConfiguration, self.clock_configuration),
            (Register::Enable, 1),
            (Register::Request, 0),
            (Register::Reset, 0),
            (Register::Sof, 0x41),
            (Register::Modules, 0x000fe601),
            (Register::Sources, 9),
        ] {
            if bus.read(register)? != value {
                return Err(Error::Configuration);
            }
        }
        Ok(())
    }
    fn addresses(bus: &mut impl Registers) -> Result<[u32; 2], Error> {
        Ok([bus.read(Register::Layer0)?, bus.read(Register::Layer3)?])
    }
    fn tick(&mut self, now: u64, strict: bool) -> Result<(), Error> {
        let delta = now.checked_sub(self.started).ok_or(Error::Clock)?;
        if now < self.last_tick || (strict && now == self.last_tick) {
            return Err(Error::Clock);
        }
        if delta >= self.budget {
            return Err(Error::Timeout);
        }
        self.last_tick = now;
        Ok(())
    }
    pub fn verify(&mut self, bus: &mut impl Registers) -> Result<(), Error> {
        let result = (|| {
            if self.state != State::Unverified {
                return Err(Error::Ownership);
            }
            self.configuration(bus)?;
            if bus.read(Register::DisplayEnable)? != 1 || Self::addresses(bus)? != ORIGINAL {
                return Err(Error::Configuration);
            }
            self.state = State::Ready;
            Ok(())
        })();
        self.latch(result)
    }
    fn begin(
        &mut self,
        bus: &mut impl Registers,
        now: u64,
        restoring: bool,
        target: [u32; 2],
    ) -> Result<(), Error> {
        self.configuration(bus)?;
        if bus.read(Register::DisplayEnable)? > 1
            || Self::addresses(bus)?
                .iter()
                .any(|v| !Register::Layer0.writable(*v))
        {
            return Err(Error::Configuration);
        }
        self.started = now;
        self.last_tick = now;
        self.idle_tick = 0;
        self.idle_flow = 0;
        self.idle_samples = 0;
        self.frames = 0;
        self.restoring = restoring;
        self.target = target;
        self.modified = true; // A lost stop acknowledgement may already have stopped OVL.
        self.state = State::Stopping;
        bus.write(Register::DisplayEnable, 0)?;
        if bus.read(Register::DisplayEnable)? != 0 {
            return Err(Error::Readback);
        }
        // Same stop acknowledgement as the exact saved CPU path. Errors are
        // observed first, never cleared to turn a failed transaction into success.
        if bus.read(Register::InterruptStatus)? & frame_irq::ERRORS != 0 {
            return Err(Error::Frame);
        }
        bus.write(Register::InterruptStatus, 0)
    }
    pub fn select_spare(&mut self, bus: &mut impl Registers, now: u64) -> Result<(), Error> {
        let result = if self.state == State::Ready {
            self.begin(bus, now, false, [SPARE; 2])
        } else {
            Err(Error::Ownership)
        };
        self.latch(result)
    }
    pub fn restore_addresses(&mut self, bus: &mut impl Registers, now: u64) -> Result<(), Error> {
        let result = if self.modified {
            self.begin(bus, now, true, ORIGINAL)
        } else {
            Err(Error::Ownership)
        };
        self.latch(result)
    }
    /// The stream owner can rotate only the same three inherited surfaces.
    /// Ready/Complete require the exact acknowledged predecessor. A terminal
    /// stop may have interrupted a partial publication, so Quiescent accepts
    /// any of the owned addresses only after rechecking disabled/idle.
    pub(super) fn select_buffer(
        &mut self,
        bus: &mut impl Registers,
        output: usize,
        now: u64,
    ) -> Result<(), Error> {
        let result = (|| {
            if output >= 3 {
                return Err(Error::Ownership);
            }
            match self.state {
                State::Ready | State::Complete => {
                    let expected = if self.state == State::Ready {
                        ORIGINAL
                    } else {
                        self.target
                    };
                    if Self::addresses(bus)? != expected || bus.read(Register::DisplayEnable)? != 1
                    {
                        return Err(Error::Readback);
                    }
                }
                State::Quiescent => {
                    if bus.read(Register::DisplayEnable)? != 0
                        || !readers_idle(bus.read(Register::Flow)?)
                    {
                        return Err(Error::NotIdle);
                    }
                }
                _ => return Err(Error::Ownership),
            }
            self.begin(bus, now, false, [BASE + output as u32 * FRAME_BYTES; 2])
        })();
        self.latch(result)
    }
    /// Reserve the existing deadline before waiting for a fresh frame event.
    /// Rendering completion must not itself publish an address mid-frame.
    /// This does not touch MMIO or retire any reader.
    pub(super) fn wait_live_frame(&mut self, now: u64) -> Result<(), Error> {
        let result = (|| {
            if !matches!(self.state, State::Ready | State::Complete) {
                return Err(Error::Ownership);
            }
            if now < self.last_tick {
                return Err(Error::Clock);
            }
            self.started = now;
            self.last_tick = now;
            self.state = State::WaitingFrame;
            Ok(())
        })();
        self.latch(result)
    }
    /// Address-only update after the owner's freshly armed frame-end event.
    /// Both layers
    /// retain valid, fully rendered surfaces throughout publication. Layer 0
    /// changes first, behind the opaque full-screen layer 3. The caller keeps
    /// every predecessor reserved until TWO newly armed frame ends complete:
    /// one permits the next-SOF register latch, the second drains that frame.
    /// No MMIO address read is treated as active-bank or panel/vblank feedback.
    ///
    /// This is the stock address configuration operation, distinct from the
    /// stop/idle transaction used for revocation, erasure and teardown.
    pub(super) fn select_buffer_live(
        &mut self,
        bus: &mut impl Registers,
        output: usize,
        now: u64,
    ) -> Result<(), Error> {
        let result = (|| {
            if output >= 3 || self.state != State::WaitingFrame {
                return Err(Error::Ownership);
            }
            self.tick(now, true)?;
            self.configuration(bus)?;
            let expected = self.target;
            if bus.read(Register::DisplayEnable)? != 1 || Self::addresses(bus)? != expected {
                return Err(Error::Readback);
            }
            if bus.read(Register::InterruptStatus)? & frame_irq::ERRORS != 0 {
                return Err(Error::Frame);
            }
            // Preserve the deadline established at rendering completion. A
            // delayed/missing frame event cannot renew its own timeout.
            self.idle_tick = 0;
            self.idle_flow = 0;
            self.idle_samples = 0;
            self.frames = 0;
            self.restoring = false;
            self.target = [BASE + output as u32 * FRAME_BYTES; 2];
            // Reserve before either write: an error can leave mixed readers.
            self.modified = true;
            self.addresses_dirty = true;
            for (register, value) in [Register::Layer0, Register::Layer3]
                .into_iter()
                .zip(self.target)
            {
                bus.write(register, value)?;
                if bus.read(register)? != value {
                    return Err(Error::Readback);
                }
            }
            if bus.read(Register::DisplayEnable)? != 1 {
                return Err(Error::Readback);
            }
            self.state = State::Frames;
            Ok(())
        })();
        self.latch(result)
    }
    /// Explicit loss/revocation path. The owner stops after poll_idle succeeds;
    /// no address publication or restart is implied by this operation.
    pub(super) fn stop_readers(&mut self, bus: &mut impl Registers, now: u64) -> Result<(), Error> {
        let result = self.begin(bus, now, true, ORIGINAL);
        self.latch(result)
    }
    /// Check timeouts even when no interrupt arrives. Do not advance the last
    /// frame timestamp: a queued, fresh IRQ may predate this deadline check.
    pub(super) fn check_deadline(&mut self, now: u64) -> Result<(), Error> {
        let result = if !matches!(
            self.state,
            State::WaitingFrame | State::Stopping | State::Quiescent | State::Frames
        ) {
            Err(Error::Ownership)
        } else if now < self.last_tick {
            Err(Error::Clock)
        } else if now - self.started >= self.budget {
            Err(Error::Timeout)
        } else {
            Ok(())
        };
        self.latch(result)
    }
    /// At most three reads per pending call. Two distinct timer observations
    /// of idle are required, while EN stays zero and no display fault occurs.
    pub fn poll_idle(&mut self, bus: &mut impl Registers, now: u64) -> Result<bool, Error> {
        let result = (|| {
            if self.state != State::Stopping {
                return Err(Error::Ownership);
            }
            self.tick(now, false)?;
            if bus.read(Register::DisplayEnable)? != 0 {
                return Err(Error::Readback);
            }
            if bus.read(Register::InterruptStatus)? & frame_irq::ERRORS != 0 {
                return Err(Error::Frame);
            }
            let flow = bus.read(Register::Flow)?;
            if !readers_idle(flow) {
                self.idle_samples = 0;
                return Ok(false);
            }
            if self.idle_samples == 0 {
                self.idle_samples = 1;
                self.idle_tick = now;
            } else if now > self.idle_tick {
                self.idle_samples = 2;
                self.idle_tick = now;
                self.idle_flow = flow;
                self.state = State::Quiescent;
                return Ok(true);
            }
            Ok(false)
        })();
        self.latch(result)
    }
    /// Publication occurs only while disabled AND observed idle. The IRQ owner
    /// subsequently clears stale status and arms a fresh frame-end observation.
    pub fn publish(&mut self, bus: &mut impl Registers, now: u64) -> Result<(), Error> {
        let result = (|| {
            if self.state != State::Quiescent {
                return Err(Error::Ownership);
            }
            self.tick(now, false)?;
            self.configuration(bus)?;
            if bus.read(Register::DisplayEnable)? != 0 || !readers_idle(bus.read(Register::Flow)?) {
                return Err(Error::NotIdle);
            }
            if Self::addresses(bus)?
                .iter()
                .any(|v| !Register::Layer0.writable(*v))
            {
                return Err(Error::Configuration);
            }
            if bus.read(Register::InterruptStatus)? & frame_irq::ERRORS != 0 {
                return Err(Error::Frame);
            }
            self.addresses_dirty = true; // Before either address can change.
            for (r, value) in [Register::Layer0, Register::Layer3]
                .into_iter()
                .zip(self.target)
            {
                bus.write(r, value)?;
                if bus.read(r)? != value {
                    return Err(Error::Readback);
                }
            }
            bus.write(Register::DisplayEnable, 1)?;
            if bus.read(Register::DisplayEnable)? != 1 {
                return Err(Error::Readback);
            }
            self.state = State::Frames;
            Ok(())
        })();
        self.latch(result)
    }
    /// Cleanup when a failed stop changed no address. This restores the known
    /// running image even if idle was unavailable; it never grants a flip.
    pub fn resume_unchanged(&mut self, bus: &mut impl Registers, now: u64) -> Result<(), Error> {
        let result = (|| {
            if !self.modified || self.addresses_dirty {
                return Err(Error::Ownership);
            }
            self.configuration(bus)?;
            if bus.read(Register::DisplayEnable)? > 1 || Self::addresses(bus)? != ORIGINAL {
                return Err(Error::Configuration);
            }
            self.started = now;
            self.last_tick = now;
            self.restoring = true;
            self.target = ORIGINAL;
            self.frames = 0;
            bus.write(Register::DisplayEnable, 1)?;
            if bus.read(Register::DisplayEnable)? != 1 {
                return Err(Error::Readback);
            }
            self.state = State::Frames;
            Ok(())
        })();
        self.latch(result)
    }
    pub const fn addresses_may_have_changed(&self) -> bool {
        self.addresses_dirty
    }
    pub fn frame(
        &mut self,
        bus: &mut impl Registers,
        raw: u32,
        now: u64,
    ) -> Result<Progress, Error> {
        let result = (|| {
            if self.state != State::Frames {
                return Err(Error::Ownership);
            }
            self.tick(now, true)?;
            if raw & frame_irq::FRAME_END == 0 || raw & frame_irq::ERRORS != 0 {
                return Err(Error::Frame);
            }
            self.configuration(bus)?;
            if bus.read(Register::DisplayEnable)? != 1 || Self::addresses(bus)? != self.target {
                return Err(Error::Readback);
            }
            self.frames += 1;
            if self.frames < 2 {
                return Ok(Progress::Pending);
            }
            self.state = if self.restoring {
                State::Restored
            } else {
                State::Complete
            };
            if self.restoring {
                self.modified = false;
                self.addresses_dirty = false;
            }
            Ok(Progress::Resumed(Receipt {
                flow: self.idle_flow,
                idle_samples: self.idle_samples,
                frames: self.frames,
                tick: now,
                elapsed_ticks: now - self.started,
                idle_ticks: self.idle_tick.saturating_sub(self.started),
            }))
        })();
        self.latch(result)
    }
}
