//! Deferred orchestration of the qualified charger policy. No MMIO, waiting,
//! allocations or IRQ work. The BSP retains each bus lease until its reply.
//! One request at a time; an uncertain charger transfer is never repeated.
use super::{
    Error, HZ, Operation, Owner, Phase, Scope, Sensors,
    snapshot::{Image, Snapshot},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Charger(Operation),
    Measure,
}
#[derive(Clone, Copy, Debug)]
pub struct Measurements {
    pub observed_at: u64,
    pub voltage_mv: u16,
    pub thermistor_mv: u16,
    pub supply_mv: u16,
    pub current_ua: i32,
}
#[derive(Clone, Copy, Debug)]
pub enum Reply {
    Charger(Option<u8>),
    Measurements(Measurements),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Initial,
    Drive,
    Measure,
    Verify,
    Idle,
    Final,
    Complete,
    Failed,
    Parked,
}
pub struct Service {
    scope: Scope,
    state: State,
    owner: Option<Owner>,
    snapshot: Snapshot,
    initial: Image,
    image: Image,
    pending: Option<Request>,
    measurements: Option<Measurements>,
    latest: Option<Sensors>,
    samples: u32,
    feeds: u32,
    due: u64,
    last: u64,
    stop: bool,
    started: bool,
    reason: Option<Error>,
}
impl Service {
    pub const fn new(now: u64) -> Self {
        Self::in_scope(now, Scope::Trial)
    }
    pub const fn in_scope(now: u64, scope: Scope) -> Self {
        Self {
            scope,
            state: State::Initial,
            owner: None,
            snapshot: Snapshot::new(now),
            initial: Image {
                registers: [0; 12],
                latched_fault: 0,
            },
            image: Image {
                registers: [0; 12],
                latched_fault: 0,
            },
            pending: None,
            measurements: None,
            latest: None,
            samples: 0,
            feeds: 0,
            due: now,
            last: now,
            stop: false,
            started: false,
            reason: None,
        }
    }
    pub const fn state(&self) -> State {
        self.state
    }
    pub const fn reason(&self) -> Option<Error> {
        self.reason
    }
    /// A fatal cause is retained while healthy I2C closes the charger. It
    /// must be visible before that drain reaches Complete or Failed. Cable
    /// removal and electrical/thermal pauses remain recoverable observations.
    pub fn terminal_failure(&self) -> bool {
        self.state == State::Failed
            || matches!(
                self.reason,
                Some(
                    Error::Identity
                        | Error::InitialState
                        | Error::Stale
                        | Error::Time
                        | Error::Protocol
                        | Error::Readback
                        | Error::Transport
                        | Error::Deadline
                )
            )
    }
    pub const fn samples(&self) -> u32 {
        self.samples
    }
    pub const fn feeds(&self) -> u32 {
        self.feeds
    }
    pub const fn latest(&self) -> Option<Sensors> {
        self.latest
    }
    pub const fn initial_image(&self) -> Image {
        self.initial
    }
    pub const fn latest_image(&self) -> Image {
        self.image
    }
    pub fn active(&self) -> bool {
        self.owner
            .as_ref()
            .is_some_and(|o| matches!(o.phase(), Phase::Active | Phase::Feed))
    }
    /// Stop is sticky. An in-flight request stays owned until its completion;
    /// cancellation cannot turn an uncertain write into an idle bus.
    pub fn stop(&mut self) {
        self.stop = true;
    }
    fn fail(&mut self, error: Error) -> Error {
        self.reason.get_or_insert(error);
        self.state = State::Failed;
        error
    }
    fn time(&mut self, now: u64) -> Result<(), Error> {
        if self.state == State::Failed {
            return Err(self.reason.unwrap_or(Error::Protocol));
        }
        if now.wrapping_sub(self.last) > i64::MAX as u64 {
            return Err(self.fail(Error::Time));
        }
        self.last = now;
        Ok(())
    }
    fn close(&mut self, reason: Option<Error>, now: u64) -> Result<(), Error> {
        if let Some(e) = reason {
            self.reason.get_or_insert(e);
        }
        let Some(owner) = self.owner.as_mut() else {
            // Resident observation has not written anything. Re-read the
            // disabled preimages before reporting a completed explicit stop.
            self.snapshot = Snapshot::new(now);
            self.state = State::Final;
            return Ok(());
        };
        match owner.phase() {
            Phase::Ready | Phase::Active => owner.stop(now)?,
            Phase::Disable | Phase::Restore => {}
            _ => return Err(Error::Protocol),
        }
        self.state = State::Drive;
        Ok(())
    }
    /// One bounded state transition, at most one newly offered request.
    /// The caller must never treat None as completion; consult state/deadline.
    pub fn next(&mut self, now: u64) -> Result<Option<Request>, Error> {
        self.time(now)?;
        if !self.started {
            // Construction reserves ownership but performs no transaction.
            // The one-second snapshot budget starts with its first request,
            // after cold platform initialization, and is never refreshed by
            // polling an outstanding request or by a failed transfer.
            self.snapshot = Snapshot::new(now);
            self.started = true;
        }
        if self.pending.is_some() || self.state == State::Complete {
            return Ok(None);
        }
        if self.stop
            && matches!(
                self.state,
                State::Measure | State::Verify | State::Idle | State::Parked
            )
        {
            self.close(None, now).map_err(|e| self.fail(e))?;
        }
        let result = self.step(now);
        match result {
            Ok(request) => {
                self.pending = request;
                Ok(request)
            }
            Err(e) => Err(self.fail(e)),
        }
    }
    fn step(&mut self, now: u64) -> Result<Option<Request>, Error> {
        match self.state {
            State::Initial | State::Verify | State::Final => Ok(self
                .snapshot
                .next(now)?
                .map(|r| Request::Charger(Operation::Read(r as u8)))),
            State::Drive => {
                let owner = self.owner.as_mut().ok_or(Error::Protocol)?;
                if self.stop && matches!(owner.phase(), Phase::Ready | Phase::Active) {
                    owner.stop(now)?;
                }
                let active = owner.phase() == Phase::Active;
                let op = owner.next(now)?;
                if active && owner.phase() == Phase::Disable {
                    self.reason.get_or_insert(Error::Stale);
                }
                if let Some(op) = op {
                    return Ok(Some(Request::Charger(op)));
                }
                self.state = match owner.phase() {
                    Phase::Ready => State::Measure,
                    Phase::Active => State::Idle,
                    Phase::Complete => {
                        self.snapshot = Snapshot::new(now);
                        State::Final
                    }
                    _ => return Err(Error::Protocol),
                };
                Ok(None)
            }
            State::Measure => Ok(Some(Request::Measure)),
            State::Idle => {
                let last = self.latest.ok_or(Error::Protocol)?.observed_at;
                if now.wrapping_sub(last) > 2 * HZ {
                    self.close(Some(Error::Stale), now)?;
                } else if now.wrapping_sub(self.due) < 1 << 63 {
                    self.state = State::Measure;
                }
                Ok(None)
            }
            State::Parked => {
                if now.wrapping_sub(self.due) < 1 << 63 {
                    self.state = State::Measure;
                }
                Ok(None)
            }
            State::Complete => Ok(None),
            State::Failed => Err(Error::Protocol),
        }
    }
    pub fn accept(&mut self, reply: Result<Reply, Error>, now: u64) -> Result<(), Error> {
        self.time(now)?;
        let request = self
            .pending
            .take()
            .ok_or_else(|| self.fail(Error::Protocol))?;
        // A metrology failure quarantines WACS in the BSP, but the independent
        // I2C channel can still disable and restore the charger. Never enable
        // or feed on a stale/failed/missing sample.
        if request == Request::Measure
            && let Err(e) = reply
        {
            return self.close(Some(e), now).map_err(|e| self.fail(e));
        }
        let reply = reply.map_err(|e| self.fail(e))?;
        let result = (|| match (request, reply) {
            (Request::Measure, Reply::Measurements(sample)) => {
                self.measurements = Some(sample);
                self.snapshot = Snapshot::new(now);
                self.state = State::Verify;
                Ok(())
            }
            (Request::Charger(_), Reply::Charger(value)) if self.state == State::Drive => {
                let owner = self.owner.as_mut().ok_or(Error::Protocol)?;
                let feeding = owner.phase() == Phase::Feed;
                owner.accept(Ok(value), now)?;
                if feeding && owner.phase() == Phase::Active {
                    self.feeds = self.feeds.saturating_add(1);
                }
                Ok(())
            }
            (Request::Charger(Operation::Read(_)), Reply::Charger(Some(value)))
                if matches!(self.state, State::Initial | State::Verify | State::Final) =>
            {
                match self.snapshot.accept(Ok(value), now)? {
                    None => Ok(()),
                    Some(image) => self.complete_snapshot(image, now),
                }
            }
            _ => Err(Error::Protocol),
        })();
        result.map_err(|e| self.fail(e))
    }
    fn complete_snapshot(&mut self, image: Image, now: u64) -> Result<(), Error> {
        self.image = image;
        match self.state {
            State::Initial => {
                self.initial = image;
                if self.scope == Scope::Resident {
                    Self::disabled(&image)?;
                    self.state = State::Measure;
                } else {
                    self.owner = Some(Owner::new(image.registers, now)?);
                    self.state = State::Drive;
                }
            }
            State::Verify => {
                let m = self.measurements.take().ok_or(Error::Protocol)?;
                let sample = Sensors {
                    observed_at: m.observed_at,
                    voltage_mv: m.voltage_mv,
                    thermistor_mv: m.thermistor_mv,
                    thermistor_supply_mv: m.supply_mv,
                    current_ua: m.current_ua,
                    status: image.registers[8],
                    fault: image.registers[9] | image.latched_fault,
                    input_status: image.registers[10],
                };
                // A safety-timer/watchdog/charger fault is not a cable event.
                // Do not reset the charging cycle until a fresh boot/review.
                if self.scope == Scope::Resident && sample.fault != 0 {
                    return self.close(Some(Error::Readback), now);
                }
                if self.owner.is_none() {
                    Self::disabled(&image)?;
                    // Do not silently adopt register changes by another owner
                    // while disconnected or thermally paused.
                    if image.registers[..8] != self.initial.registers[..8] {
                        return Err(Error::Readback);
                    }
                    self.latest = Some(sample);
                    self.samples = self.samples.saturating_add(1);
                    self.due = m.observed_at.wrapping_add(HZ);
                    match sample.validate_in(now, false, self.scope) {
                        Ok(()) => {
                            self.owner = Some(Owner::in_scope(image.registers, now, self.scope)?);
                            self.reason = None;
                            self.state = State::Drive;
                        }
                        Err(
                            e @ (Error::Supply
                            | Error::Temperature
                            | Error::Voltage
                            | Error::Current),
                        ) => {
                            self.reason = Some(e);
                            self.state = State::Parked;
                        }
                        Err(e) => return Err(e),
                    }
                    return Ok(());
                }
                let owner = self.owner.as_mut().ok_or(Error::Protocol)?;
                if !owner.configuration_matches(&image.registers) {
                    // No transfer is outstanding; close over the healthy I2C
                    // bus, retain the mismatch, never feed reset defaults.
                    return self.close(Some(Error::Readback), now);
                }
                let result = if owner.phase() == Phase::Ready {
                    owner.enable(sample, now)
                } else {
                    owner.monitor(sample, now)
                };
                if let Err(e) = result {
                    return self.close(Some(e), now);
                }
                self.samples = self.samples.saturating_add(1);
                self.latest = Some(sample);
                self.due = m.observed_at.wrapping_add(HZ);
                self.state = State::Drive;
            }
            State::Final => {
                if image.registers[..8] != self.initial.registers[..8]
                    || image.registers[1] & 0x10 != 0
                {
                    return Err(Error::Readback);
                }
                if self.scope == Scope::Resident
                    && !self.stop
                    && matches!(
                        self.reason,
                        Some(Error::Supply | Error::Temperature | Error::Voltage | Error::Current)
                    )
                {
                    self.owner = None;
                    self.state = State::Parked;
                    self.due = now.wrapping_add(HZ);
                } else {
                    self.state = State::Complete;
                }
            }
            _ => return Err(Error::Protocol),
        }
        Ok(())
    }
    /// Board ticks, not a graphical frame deadline. Busy work is paced at
    /// 50 us; idle monitoring sleeps until the next complete sample is due.
    pub fn next_deadline(&self) -> Option<u64> {
        match self.state {
            State::Complete | State::Failed => None,
            State::Idle | State::Parked if !self.stop => Some(self.due),
            _ => Some(self.last.wrapping_add(HZ / 20_000)),
        }
    }
    fn disabled(image: &Image) -> Result<(), Error> {
        let r = image.registers;
        if r[11] != 0x3c {
            return Err(Error::Identity);
        }
        if r[0] & 0x80 != 0 || r[1] & 0x70 != 0 || r[5] & 0x40 != 0 || r[7] & 0xa0 != 0 {
            return Err(Error::InitialState);
        }
        Ok(())
    }
}
const _: () = assert!(core::mem::size_of::<Service>() <= 320);
