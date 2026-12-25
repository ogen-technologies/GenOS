//! Local, optional assistant admission. A provider proposes work; the trusted
//! action broker retains authorization and per-invocation confirmation.
use crate::Error;
pub mod intent;
pub mod voice;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Execution {
    Cpu,
    Accelerator,
}
/// A Rust callback is not an isolation boundary. Only an executor which can
/// preempt a user task or cancel/drain its accelerator may advertise readiness.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Isolation {
    #[default]
    Unavailable,
    UserTask,
    CancellableAccelerator,
}
pub const MAX_STEP_US: u32 = 5_000;
/// Measured/admitted resources supplied by the platform and service owner.
/// Model names and a CPU marketing name cannot establish these capabilities.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Budget {
    pub memory_bytes: u64,
    pub cpu_millis_per_second: u16,
    pub accelerator: bool,
    pub microphone: bool,
    pub isolation: Isolation,
    pub max_step_us: u32,
}
impl Budget {
    pub const UNAVAILABLE: Self = Self {
        memory_bytes: 0,
        cpu_millis_per_second: 0,
        accelerator: false,
        microphone: false,
        isolation: Isolation::Unavailable,
        max_step_us: 0,
    };
}
/// Preferences express user intent only. The microphone also needs a live
/// application permission and an admitted capture/execution owner.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Preferences {
    pub enabled: bool,
    pub voice: bool,
}
impl Preferences {
    pub fn encode(self) -> [u8; 16] {
        let mut out = [0; 16];
        out[..5].copy_from_slice(b"OGAP\x01");
        out[5] = u8::from(self.enabled) | u8::from(self.voice) << 1;
        out
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() != 16
            || &bytes[..5] != b"OGAP\x01"
            || bytes[5] & !3 != 0
            || bytes[6..].iter().any(|b| *b != 0)
        {
            return Err(Error::Invalid);
        }
        Ok(Self {
            enabled: bytes[5] & 1 != 0,
            voice: bytes[5] & 2 != 0,
        })
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Requirements {
    pub memory_bytes: u64,
    pub cpu_millis_per_second: u16,
    pub execution: Execution,
    pub voice: bool,
    pub max_step_us: u32,
}
impl Requirements {
    pub fn fits(self, budget: Budget) -> bool {
        self.memory_bytes != 0
            && self.cpu_millis_per_second != 0
            && self.cpu_millis_per_second <= 1000
            && self.memory_bytes <= budget.memory_bytes
            && self.cpu_millis_per_second <= budget.cpu_millis_per_second
            && self.max_step_us != 0
            && self.max_step_us <= budget.max_step_us
            && budget.max_step_us <= MAX_STEP_US
            && matches!(
                (self.execution, budget.isolation),
                (Execution::Cpu, Isolation::UserTask)
                    | (Execution::Accelerator, Isolation::CancellableAccelerator)
            )
            && (self.execution != Execution::Accelerator || budget.accelerator)
            && (!self.voice || budget.microphone)
    }
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Availability {
    #[default]
    Unavailable,
    NeedsConsent,
    Ready,
    Busy,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Consent {
    pub enabled: bool,
    pub microphone: bool,
}
/// Identity of one local request; never accepted from model output.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
    pub generation: u64,
    pub security_epoch: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Idle,
    Listening,
    Working,
    Review,
    SuspendedBudget,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Refresh,
    Configure(Preferences),
    Begin,
    Cancel,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    pub generation: u64,
    pub epoch: u64,
    pub command: Command,
}
impl Request {
    pub const fn valid(self) -> bool {
        self.generation != 0
    }
}
pub const PROVIDER_CAPACITY: usize = 4;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProviderId(pub [u8; 16]);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Registration {
    pub id: ProviderId,
    pub generation: u64,
    pub requirements: Requirements,
}
/// Bounded metadata catalogue. Registration proves only reviewed resource
/// admission; readiness still requires a real Runner and current permissions.
pub struct Registry {
    entries: [Option<Registration>; PROVIDER_CAPACITY],
    generation: u64,
}
impl Default for Registry {
    fn default() -> Self {
        Self {
            entries: [None; PROVIDER_CAPACITY],
            generation: 0,
        }
    }
}
impl Registry {
    pub fn register(
        &mut self,
        id: ProviderId,
        requirements: Requirements,
        budget: Budget,
    ) -> Result<Registration, Error> {
        if id.0 == [0; 16] {
            return Err(Error::Invalid);
        }
        if !requirements.fits(budget) {
            return Err(Error::Unavailable);
        }
        let index = self
            .entries
            .iter()
            .position(|e| e.is_some_and(|e| e.id == id))
            .or_else(|| self.entries.iter().position(Option::is_none))
            .ok_or(Error::Capacity)?;
        self.generation = self.generation.checked_add(1).ok_or(Error::Capacity)?;
        let entry = Registration {
            id,
            generation: self.generation,
            requirements,
        };
        self.entries[index] = Some(entry);
        Ok(entry)
    }
    pub fn current(&self, registration: Registration) -> bool {
        self.entries.contains(&Some(registration))
    }
    pub fn retire(&mut self, id: ProviderId) {
        for entry in &mut self.entries {
            if entry.is_some_and(|entry| entry.id == id) {
                *entry = None;
            }
        }
    }
    pub fn len(&self) -> usize {
        self.entries.iter().flatten().count()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.iter().all(Option::is_none)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Projection {
    pub availability: Availability,
    pub phase: Phase,
    pub voice: bool,
}
impl Projection {
    pub const UNAVAILABLE: Self = Self {
        availability: Availability::Unavailable,
        phase: Phase::Idle,
        voice: false,
    };
    pub const fn replaces_home_search(self) -> bool {
        matches!(self.availability, Availability::Ready | Availability::Busy)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub projection: Projection,
    pub preferences: Preferences,
    pub providers: u8,
    pub persisted: bool,
    pub error: Option<Error>,
}
impl Snapshot {
    pub const UNAVAILABLE: Self = Self {
        projection: Projection::UNAVAILABLE,
        preferences: Preferences {
            enabled: false,
            voice: false,
        },
        providers: 0,
        persisted: false,
        error: None,
    };
}
/// Implementations run on a service context, never UI/IRQ. Each poll must obey
/// its admitted work quantum and release its private scratch on cancel/drop.
pub trait Provider {
    type Proposal;
    fn requirements(&self) -> Requirements;
    fn begin(&mut self, ticket: Ticket) -> Result<(), Error>;
    fn poll(&mut self, ticket: Ticket) -> Result<Option<Self::Proposal>, Error>;
    fn cancel(&mut self);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    Begin,
    Poll,
}
pub enum Step<T> {
    Begun,
    Pending,
    Proposal(T),
}
/// Single-use authority created by the controller, never by model output.
/// The trusted executor arms its independent CPU deadline before entering the
/// isolated task. It returns only after execution is stopped or suspended.
pub struct WorkLease {
    ticket: Ticket,
    limit_us: u32,
}
impl WorkLease {
    pub const fn ticket(&self) -> Ticket {
        self.ticket
    }
    pub const fn limit_us(&self) -> u32 {
        self.limit_us
    }
}
/// Implemented by an admitted service owner, not by the inference model. A
/// synchronous Rust Provider callback is insufficient to implement this trait.
/// cpu_time_us is the owner's cumulative executed CPU (not wall time or IRQ).
pub trait Executor {
    fn isolation(&self) -> Isolation;
    fn cpu_time_us(&self) -> u64;
    fn execute<P: Provider>(
        &mut self,
        provider: &mut P,
        operation: Operation,
        lease: WorkLease,
    ) -> Result<Step<P::Proposal>, Error>;
    /// Pause capture and execution while keeping only a bounded owned
    /// checkpoint. No hardware activity may continue during a quota wait.
    fn suspend<P: Provider>(&mut self, provider: &mut P) -> Result<(), Error>;
    /// Stop capture, cancel/drain DMA and release private model scratch before
    /// acknowledging. Failure permanently withdraws this controller's readiness.
    fn stop<P: Provider>(&mut self, provider: &mut P) -> Result<(), Error>;
}
/// Object-safe executor boundary for a retained service owner. Implementations
/// still need real preemption/cancellation admission; metadata alone is not it.
pub trait Runner {
    type Proposal;
    fn requirements(&self) -> Requirements;
    fn isolation(&self) -> Isolation;
    fn cpu_time_us(&self) -> u64;
    /// Absolute service deadline for actual pending work; None waits for an
    /// external owned wake. This must never manufacture an idle polling clock.
    fn next_deadline_ms(&self) -> Option<u64> {
        None
    }
    fn execute(
        &mut self,
        operation: Operation,
        lease: WorkLease,
    ) -> Result<Step<Self::Proposal>, Error>;
    fn suspend(&mut self) -> Result<(), Error>;
    /// Idempotent private retirement; no capture/DMA may survive this return.
    fn stop(&mut self) -> Result<(), Error>;
}
struct Pair<'a, P, E> {
    provider: &'a mut P,
    executor: &'a mut E,
}
impl<P: Provider, E: Executor> Runner for Pair<'_, P, E> {
    type Proposal = P::Proposal;
    fn requirements(&self) -> Requirements {
        self.provider.requirements()
    }
    fn isolation(&self) -> Isolation {
        self.executor.isolation()
    }
    fn cpu_time_us(&self) -> u64 {
        self.executor.cpu_time_us()
    }
    fn execute(
        &mut self,
        operation: Operation,
        lease: WorkLease,
    ) -> Result<Step<Self::Proposal>, Error> {
        self.executor.execute(self.provider, operation, lease)
    }
    fn suspend(&mut self) -> Result<(), Error> {
        self.executor.suspend(self.provider)
    }
    fn stop(&mut self) -> Result<(), Error> {
        self.executor.stop(self.provider)
    }
}

#[derive(Clone, Copy)]
pub struct Environment {
    pub budget: Budget,
    pub consent: Consent,
    pub unlocked: bool,
    pub security_epoch: u64,
    pub now_ms: u64,
}
#[derive(Clone, Copy)]
struct ActiveRequest {
    ticket: Ticket,
    deadline_ms: u64,
    requirements: Requirements,
}
#[derive(Default)]
struct CpuQuota {
    window_ms: Option<u64>,
    spent_us: u64,
    limit_us: u64,
}
impl CpuQuota {
    fn advance(&mut self, now_ms: u64, requirements: Requirements) {
        let window = *self.window_ms.get_or_insert(now_ms);
        let periods = (now_ms - window) / 1_000;
        // A changed model/budget never clears debt. Credit elapsed under the
        // previous allowance before installing the newly admitted limit.
        self.spent_us = self
            .spent_us
            .saturating_sub(periods.saturating_mul(self.limit_us));
        self.window_ms = Some(window.saturating_add(periods.saturating_mul(1_000)));
        self.limit_us = u64::from(requirements.cpu_millis_per_second) * 1_000;
    }
    fn lease_us(&self, requirements: Requirements) -> u32 {
        self.limit_us
            .saturating_sub(self.spent_us)
            .min(u64::from(requirements.max_step_us)) as u32
    }
    fn release_ms(&self) -> Option<u64> {
        (self.limit_us != 0 && self.spent_us >= self.limit_us).then(|| {
            self.window_ms
                .unwrap_or(0)
                .saturating_add((self.spent_us / self.limit_us).saturating_mul(1_000))
        })
    }
}

#[derive(Default)]
pub struct Controller {
    generation: u64,
    active: Option<ActiveRequest>,
    reviewing: bool,
    last_time: Option<u64>,
    quota: CpuQuota,
    suspended: bool,
    faulted: bool,
    observed_cpu: Option<u64>,
}
impl Controller {
    /// A failed isolation/CPU/retirement contract is permanent for this owner.
    /// The supervisor must contain the fault before admitting other work.
    pub const fn faulted(&self) -> bool {
        self.faulted
    }
    pub fn projection(
        &self,
        requirements: Option<Requirements>,
        budget: Budget,
        consent: Consent,
        unlocked: bool,
    ) -> Projection {
        let Some(requirements) = requirements.filter(|r| r.fits(budget) && !self.faulted) else {
            return Projection::UNAVAILABLE;
        };
        if !unlocked {
            return Projection::UNAVAILABLE;
        }
        let availability = if !consent.enabled || (requirements.voice && !consent.microphone) {
            Availability::NeedsConsent
        } else if self.active.is_some() || self.suspended {
            Availability::Busy
        } else {
            Availability::Ready
        };
        Projection {
            availability,
            phase: if self.reviewing {
                Phase::Review
            } else if self.suspended {
                Phase::SuspendedBudget
            } else if self.active.is_some() {
                if requirements.voice {
                    Phase::Listening
                } else {
                    Phase::Working
                }
            } else {
                Phase::Idle
            },
            voice: requirements.voice,
        }
    }
    pub fn begin<P: Provider, E: Executor>(
        &mut self,
        provider: &mut P,
        executor: &mut E,
        environment: Environment,
        timeout: u64,
    ) -> Result<Ticket, Error> {
        self.begin_runner(&mut Pair { provider, executor }, environment, timeout)
    }
    pub fn begin_runner<R: Runner + ?Sized>(
        &mut self,
        runner: &mut R,
        environment: Environment,
        timeout: u64,
    ) -> Result<Ticket, Error> {
        let Environment {
            budget,
            consent,
            unlocked,
            security_epoch,
            now_ms: now,
        } = environment;
        if self.last_time.is_some_and(|old| now < old) {
            self.cancel_runner(runner);
            return Err(Error::Denied);
        }
        self.last_time = Some(now);
        if self.active.is_none()
            && self.suspended
            && self.quota.release_ms().is_none_or(|at| now >= at)
        {
            self.suspended = false;
        }
        if security_epoch == 0
            || timeout == 0
            || timeout > 60_000
            || budget.isolation != runner.isolation()
        {
            return Err(Error::Invalid);
        }
        if self
            .projection(Some(runner.requirements()), budget, consent, unlocked)
            .availability
            != Availability::Ready
        {
            return Err(if self.active.is_some() {
                Error::Busy
            } else {
                Error::Denied
            });
        }
        let deadline = now.checked_add(timeout).ok_or(Error::Invalid)?;
        self.generation = self.generation.checked_add(1).ok_or(Error::Capacity)?;
        let ticket = Ticket {
            generation: self.generation,
            security_epoch,
        };
        let requirements = runner.requirements();
        let request = ActiveRequest {
            ticket,
            deadline_ms: deadline,
            requirements,
        };
        match self.step(runner, Operation::Begin, request, now) {
            Ok(Step::Begun) => {}
            Err(Error::Busy) if self.suspended => return Err(Error::Busy),
            Err(error) => {
                self.cancel_runner(runner);
                return Err(error);
            }
            _ => {
                self.cancel_runner(runner);
                return Err(Error::Invalid);
            }
        }
        self.active = Some(request);
        self.reviewing = false;
        Ok(ticket)
    }
    pub fn poll<P: Provider, E: Executor>(
        &mut self,
        provider: &mut P,
        executor: &mut E,
        ticket: Ticket,
        environment: Environment,
    ) -> Result<Option<P::Proposal>, Error> {
        self.poll_runner(&mut Pair { provider, executor }, ticket, environment)
    }
    pub fn poll_runner<R: Runner + ?Sized>(
        &mut self,
        runner: &mut R,
        ticket: Ticket,
        environment: Environment,
    ) -> Result<Option<R::Proposal>, Error> {
        let Environment {
            budget,
            consent,
            unlocked,
            security_epoch,
            now_ms: now,
        } = environment;
        if self.active.is_some_and(|request| request.ticket != ticket) {
            // A late completion for an old request cannot cancel a new one.
            return Err(Error::Denied);
        }
        let valid = self.active.is_some_and(|request| {
            request.ticket == ticket
                && security_epoch == ticket.security_epoch
                && unlocked
                && now < request.deadline_ms
                && self.last_time.is_none_or(|last| now >= last)
                && request.requirements == runner.requirements()
                && request.requirements.fits(budget)
                && budget.isolation == runner.isolation()
                && consent.enabled
                && (!request.requirements.voice || consent.microphone)
        });
        if !valid {
            self.cancel_runner(runner);
            return Err(Error::Denied);
        }
        self.last_time = Some(now);
        if self.reviewing {
            return Err(Error::Busy);
        }
        let request = self.active.ok_or(Error::Denied)?;
        match self.step(runner, Operation::Poll, request, now) {
            Ok(Step::Proposal(proposal)) => {
                // A proposal has no authority. Stop capture/inference before
                // displaying it; the action broker owns its next step.
                if runner.stop().is_err() {
                    self.faulted = true;
                    self.active = None;
                    return Err(Error::Unavailable);
                }
                self.reviewing = true;
                Ok(Some(proposal))
            }
            Ok(Step::Pending) => Ok(None),
            Err(Error::Busy) if self.suspended => Err(Error::Busy),
            Ok(Step::Begun) => {
                self.cancel_runner(runner);
                Err(Error::Invalid)
            }
            Err(error) => {
                self.cancel_runner(runner);
                Err(error)
            }
        }
    }
    fn step<R: Runner + ?Sized>(
        &mut self,
        runner: &mut R,
        operation: Operation,
        request: ActiveRequest,
        now: u64,
    ) -> Result<Step<R::Proposal>, Error> {
        let ActiveRequest {
            ticket,
            requirements,
            ..
        } = request;
        self.quota.advance(now, requirements);
        let limit_us = self.quota.lease_us(requirements);
        if limit_us == 0 {
            if self.active.is_some() && runner.suspend().is_err() {
                self.faulted = true;
                return Err(Error::Unavailable);
            }
            self.suspended = true;
            return Err(Error::Busy);
        }
        self.suspended = false;
        let start = runner.cpu_time_us();
        if self.observed_cpu.is_some_and(|last| start < last) {
            self.faulted = true;
            return Err(Error::Denied);
        }
        let result = runner.execute(operation, WorkLease { ticket, limit_us });
        let end = runner.cpu_time_us();
        let Some(elapsed) = end.checked_sub(start) else {
            self.faulted = true;
            return Err(Error::Denied);
        };
        self.observed_cpu = Some(end);
        self.quota.spent_us = self.quota.spent_us.saturating_add(elapsed);
        if elapsed > u64::from(limit_us) {
            // An executor that exceeds its isolated deadline loses readiness;
            // reporting success cannot conceal the observed CPU cost.
            self.faulted = true;
            return Err(Error::Denied);
        }
        result
    }
    /// Absolute service deadline, not a request for UI or idle polling.
    pub fn resume_at_ms(&self) -> Option<u64> {
        self.suspended.then(|| self.quota.release_ms()).flatten()
    }
    pub fn deadline_ms(&self) -> Option<u64> {
        self.active.map(|request| request.deadline_ms)
    }
    pub fn cancel<P: Provider, E: Executor>(&mut self, provider: &mut P, executor: &mut E) {
        self.cancel_runner(&mut Pair { provider, executor });
    }
    pub fn cancel_runner<R: Runner + ?Sized>(&mut self, runner: &mut R) {
        self.faulted |= runner.stop().is_err();
        self.active = None;
        self.reviewing = false;
        self.suspended = false;
    }
    /// The model was already stopped before review. Completion never renews
    /// quota or re-enters inference, and an old review cannot cancel a new one.
    pub fn finish_review(&mut self, ticket: Ticket) -> bool {
        if !self.reviewing || self.active.is_none_or(|r| r.ticket != ticket) {
            return false;
        }
        self.active = None;
        self.reviewing = false;
        self.suspended = false;
        true
    }
}
