//! Fixed board charger policy. Pure state machine, no MMIO or charge permit.
//! ETA6963 v1.7 register semantics, identity 0x3c measured on this unit.
//! A BSP must own the qualified bus and bound every deferred transaction.
use crate::thermal;
pub mod service;
pub mod snapshot;

const HZ: u64 = 13_000_000;
const ORDER: [u8; 8] = [1, 0, 2, 3, 4, 5, 6, 7];

/// The transfer reserve and the operating range are different contracts.
/// Resident operation excludes preconditioning below the ETA6963's 3.12V
/// fast-charge boundary. It never changes the Lab's 3.7V trial admission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Trial,
    Resident,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Identity,
    InitialState,
    Supply,
    Temperature,
    Voltage,
    Current,
    Stale,
    Time,
    Protocol,
    Readback,
    Transport,
    Deadline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Read(u8),
    Write(Change),
}
/// Can only be produced by this owner, never from an arbitrary register/value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    register: u8,
    value: u8,
}
impl Change {
    pub const fn register(self) -> u8 {
        self.register
    }
    pub const fn value(self) -> u8 {
        self.value
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Sensors {
    pub observed_at: u64,
    pub voltage_mv: u16,
    pub thermistor_mv: u16,
    pub thermistor_supply_mv: u16,
    pub current_ua: i32,
    /// Fresh charger PG/VBUS/thermal state and the SECOND fault register read.
    /// The first fault read is latched history and must also be retained by BSP.
    pub status: u8,
    pub fault: u8,
    pub input_status: u8,
}
impl Sensors {
    pub fn validate(self, now: u64, active: bool) -> Result<(), Error> {
        self.validate_in(now, active, Scope::Trial)
    }
    pub fn validate_in(self, now: u64, active: bool, scope: Scope) -> Result<(), Error> {
        if now.wrapping_sub(self.observed_at) > HZ * 2 {
            return Err(Error::Stale);
        }
        let minimum = match scope {
            Scope::Trial => 3700,
            Scope::Resident => 3120,
        };
        if !(minimum..=4250).contains(&self.voltage_mv) {
            return Err(Error::Voltage);
        }
        if !(-2_000_000..=600_000).contains(&self.current_ua) {
            return Err(Error::Current);
        }
        if self.status & 4 == 0
            || !matches!(self.status >> 5, 1 | 2 | 3 | 5 | 6)
            || self.status & 2 != 0
            || self.fault != 0
            || self.input_status & 0x84 != 0x80
        {
            return Err(Error::Supply);
        }
        let temperature = thermal::estimate(
            self.thermistor_mv,
            self.thermistor_supply_mv,
            self.current_ua,
        )
        .map_err(|_| Error::Temperature)?;
        // Restart hysteresis: do not chatter at the hot/cold boundaries.
        let range = if active { 6..=44 } else { 10..=40 };
        if !range.contains(&temperature.celsius) {
            return Err(Error::Temperature);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Configure,
    Ready,
    Enable,
    Active,
    Feed,
    Disable,
    Restore,
    Complete,
    Failed,
}

pub struct Owner {
    scope: Scope,
    initial: [u8; 8],
    configured: [u8; 8],
    phase: Phase,
    cursor: u8,
    verify: bool,
    pending: Option<Operation>,
    failure: Option<Error>,
    started: u64,
    last: u64,
    feed_at: u64,
    measured_at: u64,
    exchanges: u16,
}
impl Owner {
    /// Cold adoption of an already-disabled charger only. Read all registers
    /// and identity twice with the existing bounded reader before calling.
    pub fn new(raw: [u8; 12], now: u64) -> Result<Self, Error> {
        Self::in_scope(raw, now, Scope::Trial)
    }
    pub fn in_scope(raw: [u8; 12], now: u64, scope: Scope) -> Result<Self, Error> {
        if raw[11] != 0x3c {
            return Err(Error::Identity);
        }
        if raw[0] & 0x80 != 0 || raw[1] & 0x70 != 0 || raw[5] & 0x40 != 0 || raw[7] & 0xa0 != 0 {
            return Err(Error::InitialState);
        }
        if raw[8] & 4 == 0
            || !matches!(raw[8] >> 5, 1 | 2 | 3 | 5 | 6)
            || raw[9] & 0x7f != 0
            || raw[10] & 0x84 != 0x80
        {
            return Err(Error::Supply);
        }
        let mut initial = [0; 8];
        initial.copy_from_slice(&raw[..8]);
        let mut configured = initial;
        // 500mA input is valid even for the observed "unknown adapter" type.
        // Do not copy Recovery's 1.9A/1.8A limits to a PC USB port.
        configured[0] = (initial[0] & !31) | 4;
        configured[1] = initial[1]; // Disabled until complete readback + sensors.
        configured[2] = (initial[2] & !63) | 4; // 240mA charge; preserve boost bits.
        configured[3] = 0; // 60mA precharge and termination.
        configured[4] = 0x58; // 4.2V, no top-off extension, 120mV recharge hysteresis.
        configured[5] = 0x99; // Termination, 40s watchdog, 5h safety timer, 90C die,
        // JEITA cool current 20%; no reserved-bit write.
        configured[6] = (initial[6] & 0x30) | 0x46; // 6.5V input OVP, 4.5V VINDPM.
        configured[7] = initial[7] & 0x0f; // Keep BATFET timing/reset and tracking;
        // warm voltage cap, no detection trigger.
        Ok(Self {
            scope,
            initial,
            configured,
            phase: Phase::Configure,
            cursor: 0,
            verify: false,
            pending: None,
            failure: None,
            started: now,
            last: now,
            feed_at: now,
            measured_at: now,
            exchanges: 0,
        })
    }
    pub const fn phase(&self) -> Phase {
        self.phase
    }
    pub const fn failure(&self) -> Option<Error> {
        self.failure
    }
    /// Monitor reset/configuration loss as well as sensor faults. Active charge
    /// must never continue on the device's watchdog defaults.
    pub fn configuration_matches(&self, raw: &[u8; 12]) -> bool {
        if raw[11] != 0x3c {
            return false;
        }
        let mut expected = self.configured;
        if matches!(self.phase, Phase::Active | Phase::Feed) {
            expected[1] |= 0x10;
        }
        raw[..8] == expected
    }
    fn fail(&mut self, e: Error) -> Error {
        self.failure = Some(e);
        self.phase = Phase::Failed;
        self.pending = None;
        e
    }
    fn time(&mut self, now: u64) -> Result<(), Error> {
        if let Some(e) = self.failure {
            return Err(e);
        }
        if now.wrapping_sub(self.last) > i64::MAX as u64 {
            return Err(self.fail(Error::Time));
        }
        self.last = now;
        if !matches!(self.phase, Phase::Ready | Phase::Active | Phase::Complete)
            && now.wrapping_sub(self.started) >= HZ
        {
            return Err(self.fail(Error::Deadline));
        }
        Ok(())
    }
    /// One operation is offered at a time, then retained until acknowledged.
    /// The caller never recreates a transfer while it is still pending.
    pub fn next(&mut self, now: u64) -> Result<Option<Operation>, Error> {
        self.time(now)?;
        if self.pending.is_some() {
            return Ok(None);
        }
        if self.phase == Phase::Active && now.wrapping_sub(self.measured_at) > HZ * 2 {
            self.begin(Phase::Disable, now);
        }
        let Some(change) = self.change() else {
            return Ok(None);
        };
        let op = if self.verify {
            Operation::Read(change.register)
        } else {
            Operation::Write(change)
        };
        self.pending = Some(op);
        Ok(Some(op))
    }
    fn change(&self) -> Option<Change> {
        let (register, value) = match self.phase {
            Phase::Configure => {
                let r = ORDER[usize::from(self.cursor)];
                (r, self.configured[usize::from(r)])
            }
            Phase::Restore => {
                let r = ORDER[usize::from(self.cursor)];
                (r, self.initial[usize::from(r)])
            }
            Phase::Enable => (1, self.initial[1] | 0x10),
            Phase::Feed => (1, self.initial[1] | 0x50),
            Phase::Disable => (1, self.initial[1]),
            _ => return None,
        };
        Some(Change { register, value })
    }
    /// Read replies carry Some(byte); completed writes carry None. Any bus or
    /// protocol failure is terminal: keep the BSP lease and use the qualified
    /// return path. Never repeat an uncertain power write on this owner.
    pub fn accept(&mut self, reply: Result<Option<u8>, Error>, now: u64) -> Result<(), Error> {
        self.time(now)?;
        let Some(op) = self.pending.take() else {
            return Err(self.fail(Error::Protocol));
        };
        let value = match reply {
            Ok(v) => v,
            Err(e) => return Err(self.fail(e)),
        };
        self.exchanges += 1;
        // A configuration/stop sequence has <=34 exchanges. Feeding resets
        // this bounded sequence counter, never the external safety timer.
        if self.exchanges > 64 {
            return Err(self.fail(Error::Protocol));
        }
        match op {
            Operation::Write(_) if value.is_none() => {
                self.verify = true;
                return Ok(());
            }
            Operation::Read(_) => {
                let expected = self
                    .change()
                    .ok_or_else(|| self.fail(Error::Protocol))?
                    .value
                    & if self.phase == Phase::Feed {
                        !0x40
                    } else {
                        0xff
                    };
                if value != Some(expected) {
                    return Err(self.fail(Error::Readback));
                }
            }
            _ => return Err(self.fail(Error::Protocol)),
        }
        self.verify = false;
        self.phase = match self.phase {
            Phase::Configure | Phase::Restore => {
                self.cursor += 1;
                if self.cursor < 8 {
                    self.phase
                } else if self.phase == Phase::Configure {
                    Phase::Ready
                } else {
                    Phase::Complete
                }
            }
            Phase::Enable | Phase::Feed => {
                self.feed_at = now;
                Phase::Active
            }
            Phase::Disable => {
                self.cursor = 0;
                Phase::Restore
            }
            _ => return Err(self.fail(Error::Protocol)),
        };
        Ok(())
    }
    pub fn enable(&mut self, sample: Sensors, now: u64) -> Result<(), Error> {
        self.time(now)?;
        if self.phase != Phase::Ready || self.pending.is_some() {
            return Err(Error::Protocol);
        }
        sample.validate_in(now, false, self.scope)?;
        self.measured_at = sample.observed_at;
        self.begin(Phase::Enable, now);
        Ok(())
    }
    /// A full fresh sensor set is required even if watchdog feeding isn't due.
    /// Invalid readings cause a disable/restore sequence, never silent reuse.
    pub fn monitor(&mut self, sample: Sensors, now: u64) -> Result<(), Error> {
        self.time(now)?;
        if self.phase != Phase::Active {
            return Err(Error::Protocol);
        }
        if now.wrapping_sub(self.measured_at) > HZ * 2 {
            self.begin(Phase::Disable, now);
            return Err(Error::Stale);
        }
        if let Err(e) = sample.validate_in(now, true, self.scope) {
            self.begin(Phase::Disable, now);
            return Err(e);
        }
        if now.wrapping_sub(self.feed_at) >= 30 * HZ {
            self.begin(Phase::Disable, now);
            return Err(Error::Stale);
        }
        self.measured_at = sample.observed_at;
        if now.wrapping_sub(self.feed_at) >= 10 * HZ {
            self.begin(Phase::Feed, now);
        }
        Ok(())
    }
    /// Can close a configured but never-enabled owner too. Pending I/O must be
    /// drained before asking to stop; its result remains owned and observable.
    pub fn stop(&mut self, now: u64) -> Result<(), Error> {
        self.time(now)?;
        if !matches!(self.phase, Phase::Ready | Phase::Active) || self.pending.is_some() {
            return Err(Error::Protocol);
        }
        self.begin(Phase::Disable, now);
        Ok(())
    }
    fn begin(&mut self, phase: Phase, now: u64) {
        self.phase = phase;
        self.started = now;
        self.cursor = 0;
        self.verify = false;
        self.exchanges = 0;
    }
    pub fn next_deadline(&self) -> Option<u64> {
        match self.phase {
            Phase::Active => Some(self.measured_at.wrapping_add(HZ * 2 + 1)),
            Phase::Configure | Phase::Enable | Phase::Feed | Phase::Disable | Phase::Restore => {
                Some(self.started.wrapping_add(HZ))
            }
            _ => None,
        }
    }
}
const _: () = assert!(core::mem::size_of::<Owner>() <= 96);
