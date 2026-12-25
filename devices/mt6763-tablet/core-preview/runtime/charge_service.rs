//! Main-context charger executor. Initialization/restoration is cold; poll is
//! bounded, IRQ-enabled, allocation-free and never waits for a peripheral.
use super::{charger_bus::Bus, power_sampler::Sampler};
use ogen_t40_port::{
    charger_observation::Register,
    eta6963::{
        Error, Operation, Scope,
        service::{Reply, Request, Service, State},
    },
    i2c::Charger,
};
pub(super) struct Runtime {
    pub(super) policy: Service,
    bus: Bus,
    driver: Charger,
    pending: Option<Request>,
    sampler: Option<Sampler>,
    last: u64,
    polls: u64,
    may_charge: bool,
}
impl Runtime {
    pub(super) fn capture(now: u64) -> Result<Self, Error> {
        Self::capture_scoped(now, Scope::Trial)
    }
    pub(super) fn capture_scoped(now: u64, scope: Scope) -> Result<Self, Error> {
        // Adopt only the already-clocked cold bus and its verified pin mux.
        // This is not a request to enable clocks or reset a live controller.
        let (clocks, pins) = unsafe {
            (
                crate::arch::aarch64::mmio::read32(0x100010ac),
                crate::arch::aarch64::mmio::read32(0x100053a0),
            )
        };
        if clocks == u32::MAX || clocks & 0x600000 != 0 || pins >> 4 & 7 != 1 || pins >> 16 & 7 != 1
        {
            return Err(Error::InitialState);
        }
        let mut bus = Bus::capture().map_err(|_| Error::InitialState)?;
        let driver = Charger::init(&mut bus).map_err(|_| Error::Transport)?;
        Ok(Self {
            policy: Service::in_scope(now, scope),
            bus,
            driver,
            pending: None,
            sampler: None,
            last: now,
            polls: 0,
            may_charge: false,
        })
    }
    pub(super) fn poll(&mut self, now: u64) -> Result<(), Error> {
        let gap = now.wrapping_sub(self.last);
        self.last = now;
        self.polls = self.polls.saturating_add(1);
        if let Some(request) = self.pending {
            let result = match request {
                Request::Measure => self
                    .sampler
                    .as_mut()
                    .ok_or(Error::Protocol)?
                    .poll(now)
                    .map(|sample| sample.map(Reply::Measurements)),
                Request::Charger(Operation::Read(_)) => self
                    .driver
                    .poll(&mut self.bus, now)
                    .map(|v| v.map(|v| Reply::Charger(Some(v))))
                    .map_err(|e| {
                        super::trace::record(0x481, e as u64 + 1, gap);
                        Error::Transport
                    }),
                Request::Charger(Operation::Write(_)) => self
                    .driver
                    .poll_write(&mut self.bus, now)
                    .map(|v| v.map(|()| Reply::Charger(None)))
                    .map_err(|e| {
                        super::trace::record(0x481, e as u64 + 1, gap);
                        Error::Transport
                    }),
            };
            match result {
                Ok(None) => {}
                Ok(Some(reply)) => {
                    self.pending = None;
                    let closing = self.policy.state() == State::Final;
                    self.policy.accept(Ok(reply), now)?;
                    if closing && matches!(self.policy.state(), State::Complete | State::Parked) {
                        // Only the final stable readback proves CHG off. An
                        // earlier observation must never clear an uncertain write.
                        self.may_charge = false;
                    }
                }
                Err(e) => {
                    self.pending = None;
                    self.policy.accept(Err(e), now)?;
                }
            }
            return Ok(());
        }
        let Some(request) = self.policy.next(now)? else {
            return Ok(());
        };
        self.pending = Some(request);
        if matches!(request, Request::Charger(Operation::Write(c))
            if c.register() == 1 && c.value() & 0x10 != 0)
        {
            self.may_charge = true;
        }
        let start = match request {
            Request::Measure => {
                self.sampler = Some(Sampler::new(now));
                Ok(())
            }
            Request::Charger(operation) => self
                .bus
                .arm(operation)
                .map_err(|_| Error::Transport)
                .and_then(|()| {
                    match operation {
                        Operation::Read(r) => self.driver.start(
                            &mut self.bus,
                            Register::try_from(r).map_err(|_| Error::Protocol)?,
                            now,
                        ),
                        Operation::Write(c) => self.driver.start_write(&mut self.bus, c, now),
                    }
                    .map_err(|_| Error::Transport)
                }),
        };
        if let Err(e) = start {
            self.pending = None;
            self.policy.accept(Err(e), now)?;
        }
        Ok(())
    }
    pub(super) fn next_deadline(&self) -> Option<u64> {
        if self.pending.is_some() {
            Some(self.last.wrapping_add(super::super::HZ / 20_000))
        } else {
            self.policy.next_deadline()
        }
    }
    pub(super) fn in_flight(&self) -> bool {
        self.pending.is_some()
            || !matches!(
                self.policy.state(),
                State::Idle | State::Parked | State::Complete | State::Failed
            )
    }
    pub(super) fn raw(&self) -> Option<([u16; 4], (u16, u16))> {
        self.sampler.as_ref().map(Sampler::raw)
    }
    pub(super) fn polls(&self) -> u64 {
        self.polls
    }
    pub(super) fn may_charge(&self) -> bool {
        self.may_charge
    }
    /// Reuse the same healthy I2C owner after a cancelled power handoff.
    /// Never recapture firmware preimages, reset the bus, or retry an error.
    pub(super) fn resume(&mut self, now: u64) -> bool {
        if self.pending.is_some()
            || self.may_charge
            || self.policy.state() != State::Complete
            || !matches!(
                self.policy.reason(),
                None | Some(Error::Supply | Error::Temperature | Error::Voltage | Error::Current)
            )
        {
            return false;
        }
        self.policy = Service::in_scope(now, Scope::Resident);
        self.sampler = None;
        true
    }
    /// Called only after all charger writes/readbacks and sample leases close,
    /// with CPU IRQ masked. No FIFO, START or reset replay during restoration.
    pub(super) fn restore(&mut self) -> Result<(), Error> {
        if self.pending.is_some() || self.policy.state() != State::Complete {
            return Err(Error::Protocol);
        }
        self.bus.restore().map_err(|_| Error::Transport)
    }
}
const _: () = assert!(core::mem::size_of::<Runtime>() <= 800);
