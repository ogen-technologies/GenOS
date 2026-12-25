//! Exclusive voice-device owner. The supervisor revalidates authorization
//! before start/route/unmute and calls revoke synchronously on lost authority.
//! No codec, modem capability or policy grant is created by this state machine.
use gen_hal::audio::{
    Command, Configuration, Device, Failure, Frame, Observed, Operation, Route, Session,
};

const CONTROL_TIMEOUT: u64 = 2_000_000;
const EVENT_BUDGET: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Idle,
    Starting,
    Running,
    Stopping,
    RecoveryRequired,
}
struct Pending {
    operation: Operation,
    command: Command,
    deadline: u64,
}
pub struct Owner<D: Device> {
    device: D,
    generation: u64,
    next_id: u64,
    sequence: u64,
    phase: Phase,
    session: Option<Session>,
    config: Option<Configuration>,
    pending: Option<Pending>,
    last_now: u64,
    capture_allowed: bool,
    capture_muted: bool,
    desired_muted: bool,
    last_capture: Option<u64>,
    last_playback: Option<u64>,
    failure: Option<Failure>,
}
const _: () = assert!(core::mem::size_of::<Owner<gen_hal::audio::Unavailable>>() <= 256);
impl<D: Device> Owner<D> {
    pub fn new(device: D, generation: u64) -> Result<Self, Failure> {
        if generation == 0 {
            return Err(Failure::Invalid);
        }
        Ok(Self {
            device,
            generation,
            next_id: 0,
            sequence: 0,
            phase: Phase::Idle,
            session: None,
            config: None,
            pending: None,
            last_now: 0,
            capture_allowed: false,
            capture_muted: true,
            desired_muted: true,
            last_capture: None,
            last_playback: None,
            failure: None,
        })
    }
    pub const fn phase(&self) -> Phase {
        self.phase
    }
    pub const fn failure(&self) -> Option<Failure> {
        self.failure
    }
    pub const fn session(&self) -> Option<Session> {
        self.session
    }
    pub const fn configuration(&self) -> Option<Configuration> {
        self.config
    }
    pub const fn capture_muted(&self) -> bool {
        self.capture_muted
    }
    pub const fn control_pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn deadline(&self) -> Option<u64> {
        self.pending.as_ref().map(|p| p.deadline)
    }
    fn clock(&mut self, now: u64) -> Result<(), Failure> {
        if now < self.last_now {
            self.quarantine(Failure::ClockRollback);
            return Err(Failure::ClockRollback);
        }
        self.last_now = now;
        Ok(())
    }
    fn submit(&mut self, session: Session, command: Command, now: u64) -> Result<(), Failure> {
        let sequence = self.sequence.checked_add(1).ok_or(Failure::Capacity)?;
        let deadline = now.checked_add(CONTROL_TIMEOUT).ok_or(Failure::Capacity)?;
        let operation = Operation { session, sequence };
        self.sequence = sequence;
        if let Err(error) = self.device.command(operation, command) {
            if !matches!(
                error,
                Failure::Busy | Failure::Unsupported | Failure::Invalid | Failure::Capacity
            ) {
                self.session = Some(session);
                self.quarantine(error);
            }
            return Err(error);
        }
        self.pending = Some(Pending {
            operation,
            command,
            deadline,
        });
        Ok(())
    }
    fn submit_stop(&mut self, session: Session, now: u64) -> Result<(), Failure> {
        let sequence = self.sequence.checked_add(1).ok_or(Failure::Capacity)?;
        let deadline = now.checked_add(CONTROL_TIMEOUT).ok_or(Failure::Capacity)?;
        let operation = Operation { session, sequence };
        self.sequence = sequence;
        self.device.revoke(operation)?;
        self.pending = Some(Pending {
            operation,
            command: Command::Stop,
            deadline,
        });
        Ok(())
    }
    pub fn start(&mut self, config: Configuration, now: u64) -> Result<Session, Failure> {
        self.clock(now)?;
        if self.phase != Phase::Idle || self.pending.is_some() {
            return Err(Failure::Busy);
        }
        if !self.device.capabilities().supports(config) {
            return Err(Failure::Unsupported);
        }
        let id = self.next_id.checked_add(1).ok_or(Failure::Capacity)?;
        let session = Session {
            id,
            generation: self.generation,
        };
        self.next_id = id;
        self.submit(session, Command::Start(config), now)?;
        self.session = Some(session);
        self.phase = Phase::Starting;
        self.config = None;
        self.capture_allowed = config.capture;
        self.capture_muted = !config.capture;
        self.desired_muted = !config.capture;
        self.last_capture = None;
        self.last_playback = None;
        self.failure = None;
        Ok(session)
    }
    pub fn route(&mut self, route: Route, now: u64) -> Result<(), Failure> {
        self.clock(now)?;
        if self.phase != Phase::Running || self.pending.is_some() {
            return Err(Failure::Busy);
        }
        if !self.device.capabilities().route(route) {
            return Err(Failure::Unsupported);
        }
        let session = self.session.ok_or(Failure::Stale)?;
        self.submit(session, Command::Route(route), now)
    }
    pub fn mute(&mut self, muted: bool, now: u64) -> Result<(), Failure> {
        self.clock(now)?;
        // Privacy takes effect before a hardware acknowledgement or Busy result.
        if muted {
            self.capture_muted = true;
            self.desired_muted = true;
        }
        if self.phase != Phase::Running || self.pending.is_some() {
            return Err(Failure::Busy);
        }
        if !muted && !self.capture_allowed {
            return Err(Failure::Revoked);
        }
        self.submit(
            self.session.ok_or(Failure::Stale)?,
            Command::CaptureMuted(muted),
            now,
        )?;
        self.desired_muted = muted;
        Ok(())
    }
    pub fn revoke(&mut self, now: u64) -> Result<(), Failure> {
        self.capture_allowed = false;
        self.capture_muted = true;
        self.desired_muted = true;
        self.clock(now)?;
        if self.phase == Phase::Idle {
            return Ok(());
        }
        if self.phase == Phase::RecoveryRequired {
            return Err(Failure::Revoked);
        }
        let session = self.session.ok_or(Failure::Stale)?;
        // Stop supersedes a pending start/route. Late old replies cannot revive it.
        match self.submit_stop(session, now) {
            Ok(()) => {
                self.phase = Phase::Stopping;
                self.config = None;
                Ok(())
            }
            Err(error) => {
                if self.phase != Phase::RecoveryRequired {
                    self.quarantine(error);
                }
                Err(error)
            }
        }
    }
    fn quarantine(&mut self, failure: Failure) {
        self.capture_allowed = false;
        self.capture_muted = true;
        self.desired_muted = true;
        self.config = None;
        self.pending = None;
        self.phase = Phase::RecoveryRequired;
        self.failure = Some(failure);
        // A best-effort stop cannot grant recovery. The BSP must demonstrate
        // quiescence before replacing this owner with a fresh generation.
        if let Some(session) = self.session {
            let _ = self.submit_stop(session, self.last_now);
        }
    }
    pub fn poll(&mut self, now: u64) -> Result<usize, Failure> {
        self.clock(now)?;
        if self.phase == Phase::RecoveryRequired && self.pending.is_none() {
            return Err(self.failure.unwrap_or(Failure::Revoked));
        }
        if self.pending.as_ref().is_some_and(|p| now >= p.deadline) {
            if self.phase == Phase::RecoveryRequired {
                self.pending = None;
            } else {
                self.quarantine(Failure::Timeout);
            }
            return Err(Failure::Timeout);
        }
        let mut count = 0;
        while count < EVENT_BUDGET {
            let Some(event) = self.device.poll(now) else {
                break;
            };
            count += 1;
            let Some(pending) = self.pending.as_ref() else {
                continue;
            };
            if event.operation != pending.operation {
                continue;
            }
            let observed = match event.result {
                Ok(value) => value,
                Err(error) => {
                    if self.phase == Phase::RecoveryRequired {
                        self.pending = None;
                    } else {
                        self.quarantine(error);
                    }
                    return Err(error);
                }
            };
            match (pending.command, observed) {
                (Command::Start(expected), Observed::Started(actual)) if expected == actual => {
                    self.config = Some(actual);
                    self.phase = Phase::Running;
                }
                (Command::Stop, Observed::Stopped) => {
                    self.session = None;
                    if self.phase != Phase::RecoveryRequired {
                        self.phase = Phase::Idle;
                    }
                    self.capture_allowed = false;
                    self.capture_muted = true;
                    self.desired_muted = true;
                }
                (Command::Route(expected), Observed::Routed(actual)) if expected == actual => {
                    let Some(config) = self.config.as_mut() else {
                        self.quarantine(Failure::Stale);
                        return Err(Failure::Stale);
                    };
                    config.route = actual;
                }
                (Command::CaptureMuted(expected), Observed::CaptureMuted(actual))
                    if expected == actual =>
                {
                    self.capture_muted = actual || self.desired_muted || !self.capture_allowed;
                }
                _ => {
                    self.quarantine(Failure::Invalid);
                    return Err(Failure::Invalid);
                }
            }
            self.pending = None;
        }
        if self.phase == Phase::RecoveryRequired {
            Err(self.failure.unwrap_or(Failure::Revoked))
        } else {
            Ok(count)
        }
    }
    pub fn capture(&mut self, out: &mut Frame, now: u64) -> Result<(), Failure> {
        out.clear();
        self.clock(now)?;
        if self.phase != Phase::Running || !self.capture_allowed || self.capture_muted {
            return Err(Failure::Revoked);
        }
        let session = self.session.ok_or(Failure::Stale)?;
        if let Err(error) = self.device.capture(session, out) {
            out.clear();
            if error != Failure::Busy {
                self.quarantine(error);
            }
            return Err(error);
        }
        let valid = self
            .config
            .is_some_and(|c| out.samples().len() == c.rate.samples())
            && out.at() <= now
            && self.last_capture.is_none_or(|at| out.at() > at);
        if !valid {
            out.clear();
            self.quarantine(Failure::Invalid);
            return Err(Failure::Invalid);
        }
        self.last_capture = Some(out.at());
        Ok(())
    }
    pub fn playback(&mut self, frame: &Frame, now: u64) -> Result<(), Failure> {
        self.clock(now)?;
        if self.phase != Phase::Running {
            return Err(Failure::Revoked);
        }
        if self
            .config
            .is_none_or(|c| frame.samples().len() != c.rate.samples())
            || frame.at() > now
            || self.last_playback.is_some_and(|at| frame.at() <= at)
        {
            return Err(Failure::Invalid);
        }
        if let Err(error) = self
            .device
            .playback(self.session.ok_or(Failure::Stale)?, frame)
        {
            if error != Failure::Busy {
                self.quarantine(error);
            }
            return Err(error);
        }
        self.last_playback = Some(frame.at());
        Ok(())
    }
}
impl<D: Device> Drop for Owner<D> {
    fn drop(&mut self) {
        if self.phase != Phase::Idle {
            self.quarantine(Failure::Revoked);
        }
    }
}
