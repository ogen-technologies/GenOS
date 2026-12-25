//! Fixed-context admission and CPU accounting, independent of any architecture.
//!
//! All timestamps and budgets are monotonic microseconds. The supervisor calls
//! `pause` on IRQ entry and `dispatch` on exit so interrupt work is not charged
//! to an application. This model neither switches stacks nor grants authority.

pub const CONTEXTS: usize = 5;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Context {
    Ui,
    Resident,
    Interactive,
    Background,
    /// Kernel-owned WFI continuation; never an admitted work owner.
    Idle,
}

impl Context {
    const ORDER: [Self; 4] = [
        Self::Resident,
        Self::Interactive,
        Self::Background,
        Self::Ui,
    ];

    const fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Reservation {
    pub period_us: u64,
    pub budget_us: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OwnerReservation {
    pub reservation: Reservation,
    pub critical: bool,
}

/// BSP declaration for deadline-critical services when energy policy is used.
/// Unspecified refuses activation; an empty declaration is an explicit claim
/// that there are currently no such admitted owners, not an inferred radio.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequiredReservations {
    Unspecified,
    Declared([Option<Reservation>; 3]),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnergyDenial {
    Unspecified,
    Invalid,
    InsufficientCapacity,
    OwnerMismatch,
}
impl RequiredReservations {
    pub const NONE: Self = Self::Declared([None; 3]);
    pub fn admit(self) -> Result<u32, EnergyDenial> {
        let Self::Declared(required) = self else {
            return Err(EnergyDenial::Unspecified);
        };
        let mut share = 0u128;
        for requirement in required.into_iter().flatten() {
            if requirement.period_us == 0
                || requirement.budget_us == 0
                || requirement.budget_us >= requirement.period_us
            {
                return Err(EnergyDenial::Invalid);
            }
            share += (u128::from(requirement.budget_us) * 1_000_000)
                .div_ceil(u128::from(requirement.period_us));
        }
        // Leave some capacity for UI, transaction retirement and policy work.
        if share >= u128::from(gen_system::energy::CPU_CAPACITY_PPM) {
            return Err(EnergyDenial::InsufficientCapacity);
        }
        Ok(share as u32)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidReservation,
    TimeRegressed,
    Disabled,
    AlreadyInstalled,
    EnergyDenied(EnergyDenial),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Statistics {
    pub cpu_us: u64,
    /// CPU observed beyond a reservation because its owner yielded late.
    pub overrun_us: u64,
    pub dispatches: u64,
}

#[derive(Clone, Copy)]
struct Slot {
    reservation: Option<Reservation>,
    window: u64,
    spent: u64,
    enabled: bool,
    installed: bool,
    critical: bool,
    ready: bool,
    wake: Option<u64>,
    statistics: Statistics,
}

impl Slot {
    const fn new(now: u64, reservation: Option<Reservation>) -> Self {
        Self {
            reservation,
            window: now,
            spent: 0,
            enabled: false,
            installed: false,
            critical: false,
            ready: false,
            wake: None,
            statistics: Statistics {
                cpu_us: 0,
                overrun_us: 0,
                dispatches: 0,
            },
        }
    }

    fn advance(&mut self, now: u64, running_since: Option<u64>) {
        let mut elapsed = running_since.map_or(0, |since| now - since);
        self.statistics.cpu_us = self.statistics.cpu_us.saturating_add(elapsed);
        if let Some(reservation) = self.reservation {
            let periods = (now - self.window) / reservation.period_us;
            if periods != 0 {
                let new_window = self.window + periods * reservation.period_us;
                if let Some(since) = running_since {
                    let first_end = self.window + reservation.period_us;
                    let first_run = first_end.saturating_sub(since);
                    let first_remaining = reservation.budget_us.saturating_sub(self.spent);
                    self.statistics.overrun_us = self
                        .statistics
                        .overrun_us
                        .saturating_add(first_run.saturating_sub(first_remaining))
                        .saturating_add(
                            (periods - 1)
                                .saturating_mul(reservation.period_us - reservation.budget_us),
                        );
                    elapsed = now - new_window;
                }
                self.window = new_window;
                self.spent = 0;
            }
            let remaining = reservation.budget_us.saturating_sub(self.spent);
            self.statistics.overrun_us = self
                .statistics
                .overrun_us
                .saturating_add(elapsed.saturating_sub(remaining));
            self.spent = self.spent.saturating_add(elapsed);
        }
        if self.wake.is_some_and(|wake| now >= wake) {
            self.wake = None;
            self.ready = true;
        }
    }

    fn remaining(&self) -> u64 {
        self.reservation
            .map_or(u64::MAX, |r| r.budget_us.saturating_sub(self.spent))
    }

    /// Aggregate energy debt survives a window boundary. A late UI frame or
    /// heap continuation cannot consume 30% plus the same overrun every period.
    fn advance_energy(&mut self, now: u64, since: Option<u64>) {
        let reservation = self.reservation.expect("energy allowance");
        let periods = (now - self.window) / reservation.period_us;
        let elapsed = since.map_or(0, |since| now - since);
        let credit = periods.saturating_mul(reservation.budget_us);
        self.statistics.cpu_us = self.statistics.cpu_us.saturating_add(elapsed);
        self.statistics.overrun_us = self
            .statistics
            .overrun_us
            .saturating_add(elapsed.saturating_sub(self.remaining().saturating_add(credit)));
        self.spent = self.spent.saturating_add(elapsed).saturating_sub(credit);
        self.window = self
            .window
            .saturating_add(periods.saturating_mul(reservation.period_us));
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Decision {
    pub context: Option<Context>,
    /// End of the selected quantum, next admitted release or sleeping deadline.
    /// None adds no timer wake when every context is idle.
    pub deadline_us: Option<u64>,
}

pub struct Dispatcher {
    slots: [Slot; CONTEXTS],
    now: u64,
    running: Option<Context>,
    /// The shared heap is used only by UI and Background. Pinning its owner
    /// excludes the other heap user, but never Resident or Interactive.
    heap_owner: Option<Context>,
    /// Optional aggregate allowance for ordinary work, excluding IRQ and the
    /// maintenance-only UI continuation used to wait for replenishment.
    energy: Option<Slot>,
    required: RequiredReservations,
}

impl Dispatcher {
    pub const DEFAULT_RESERVATIONS: [Reservation; 3] = [
        Reservation {
            period_us: 5_000,
            budget_us: 1_000,
        },
        Reservation {
            period_us: 5_000,
            budget_us: 1_000,
        },
        Reservation {
            period_us: 10_000,
            budget_us: 1_000,
        },
    ];

    pub fn new(now: u64, reservations: [Reservation; 3]) -> Result<Self, Error> {
        if reservations
            .iter()
            .any(|r| r.budget_us == 0 || r.budget_us >= r.period_us)
        {
            return Err(Error::InvalidReservation);
        }
        let share: u128 = reservations
            .iter()
            .map(|r| (u128::from(r.budget_us) * 1_000_000).div_ceil(u128::from(r.period_us)))
            .sum();
        if share >= 1_000_000 {
            return Err(Error::InvalidReservation);
        }
        Ok(Self {
            slots: [
                Slot::new(now, None),
                Slot::new(now, Some(reservations[0])),
                Slot::new(now, Some(reservations[1])),
                Slot::new(now, Some(reservations[2])),
                Slot::new(now, None),
            ],
            now,
            running: None,
            heap_owner: None,
            energy: None,
            required: RequiredReservations::Unspecified,
        })
    }

    /// Reviewed BSP limits for Resident, Interactive and Background, in that
    /// order. This declaration cannot change underneath an active owner.
    pub fn configure_required(&mut self, required: RequiredReservations) -> Result<(), Error> {
        if self.energy.is_some() || self.slots.iter().any(|slot| slot.enabled && slot.critical) {
            return Err(Error::AlreadyInstalled);
        }
        self.required = required;
        Ok(())
    }

    /// Install the actual runnable owner and its reservation together. No BSP
    /// declaration alone creates a task, and an unreviewed critical owner can
    /// never appear after economy was admitted.
    pub fn install(
        &mut self,
        context: Context,
        reservation: Reservation,
        critical: bool,
        now: u64,
    ) -> Result<(), Error> {
        self.account(now)?;
        if !matches!(
            context,
            Context::Resident | Context::Interactive | Context::Background
        ) || reservation.period_us == 0
            || reservation.budget_us == 0
            || reservation.budget_us >= reservation.period_us
        {
            return Err(Error::InvalidReservation);
        }
        if self.slots[context.index()].installed {
            return Err(Error::AlreadyInstalled);
        }
        if critical {
            if self.energy.is_some() {
                self.required.admit().map_err(Error::EnergyDenied)?;
            }
            let RequiredReservations::Declared(required) = self.required else {
                return Err(Error::EnergyDenied(EnergyDenial::Unspecified));
            };
            if required[context.index() - 1] != Some(reservation) {
                return Err(Error::EnergyDenied(EnergyDenial::OwnerMismatch));
            }
        } else if let RequiredReservations::Declared(required) = self.required
            && required[context.index() - 1].is_some()
        {
            return Err(Error::EnergyDenied(EnergyDenial::OwnerMismatch));
        }
        let mut share = reservation_share(reservation);
        for slot in &self.slots {
            if slot.enabled
                && let Some(reservation) = slot.reservation
            {
                share += reservation_share(reservation);
            }
        }
        if share >= 1_000_000 {
            return Err(Error::InvalidReservation);
        }
        if self.energy.is_some() && !critical {
            let admitted = self.energy_admission().map_err(Error::EnergyDenied)?;
            if u128::from(admitted) + reservation_share(reservation)
                >= u128::from(gen_system::energy::CPU_CAPACITY_PPM)
            {
                return Err(Error::EnergyDenied(EnergyDenial::InsufficientCapacity));
            }
        }
        let mut slot = Slot::new(now, Some(reservation));
        slot.enabled = true;
        slot.installed = true;
        slot.critical = critical;
        self.slots[context.index()] = slot;
        Ok(())
    }

    pub fn energy_admission(&self) -> Result<u32, EnergyDenial> {
        let mut share = u128::from(self.required.admit()?);
        let RequiredReservations::Declared(required) = self.required else {
            return Err(EnergyDenial::Unspecified);
        };
        for context in [Context::Resident, Context::Interactive, Context::Background] {
            let slot = &self.slots[context.index()];
            if slot.enabled {
                let declared = required[context.index() - 1];
                if slot.critical != declared.is_some()
                    || (slot.critical && declared != slot.reservation)
                {
                    return Err(EnergyDenial::OwnerMismatch);
                }
                if !slot.critical
                    && let Some(reservation) = slot.reservation
                {
                    share += reservation_share(reservation);
                }
            }
        }
        if share >= u128::from(gen_system::energy::CPU_CAPACITY_PPM) {
            return Err(EnergyDenial::InsufficientCapacity);
        }
        Ok(share as u32)
    }
    pub fn owner_reservation(&self, context: Context) -> Option<OwnerReservation> {
        let slot = &self.slots[context.index()];
        (slot.enabled && context != Context::Idle)
            .then_some(slot.reservation)
            .flatten()
            .map(|reservation| OwnerReservation {
                reservation,
                critical: slot.critical,
            })
    }

    /// Deliberate, idempotent user policy. It does not change individual
    /// reservations, wall-clock deadlines or application execution limits.
    pub fn set_energy_saver(&mut self, enabled: bool, now: u64) -> Result<(), Error> {
        self.account(now)?;
        if enabled {
            self.energy_admission().map_err(Error::EnergyDenied)?;
        }
        if enabled != self.energy.is_some() {
            self.energy = enabled.then(|| {
                Slot::new(
                    now,
                    Some(Reservation {
                        period_us: gen_system::energy::PERIOD_US,
                        budget_us: gen_system::energy::CPU_BUDGET_US,
                    }),
                )
            });
        }
        Ok(())
    }
    fn energy_release(&self) -> Option<u64> {
        let energy = self.energy.as_ref()?;
        (energy.remaining() == 0 && self.heap_owner.is_none()).then(|| {
            energy.window.saturating_add(
                (energy.spent / gen_system::energy::CPU_BUDGET_US)
                    .saturating_mul(gen_system::energy::PERIOD_US),
            )
        })
    }
    /// Called at a safe UI boundary after restrictive security/terminal work.
    /// None admits ordinary work; Some parks until that absolute release.
    pub fn admit_ui(&mut self, now: u64) -> Result<Option<u64>, Error> {
        self.account(now)?;
        if let Some(release) = self.energy_release() {
            self.running = None;
            return Ok(Some(release));
        }
        if self.running.is_none() {
            self.running = Some(Context::Ui);
        }
        Ok(None)
    }

    pub fn energy_statistics(&self) -> Option<Statistics> {
        self.energy.as_ref().map(|slot| slot.statistics)
    }

    pub fn enable(&mut self, context: Context) -> bool {
        // Compatibility helper for the fixed best-effort model. Production
        // service owners enter through install(), and Idle never gets work.
        if context != Context::Idle {
            if matches!(
                context,
                Context::Resident | Context::Interactive | Context::Background
            ) && let RequiredReservations::Declared(required) = self.required
                && required[context.index() - 1].is_some()
            {
                return false;
            }
            if self.energy.is_some()
                && !self.slots[context.index()].enabled
                && let Some(reservation) = self.slots[context.index()].reservation
            {
                let Ok(admitted) = self.energy_admission() else {
                    return false;
                };
                if u128::from(admitted) + reservation_share(reservation)
                    >= u128::from(gen_system::energy::CPU_CAPACITY_PPM)
                {
                    return false;
                }
            }
            self.slots[context.index()].enabled = true;
            self.slots[context.index()].installed = true;
            return true;
        }
        false
    }

    pub fn disable(&mut self, context: Context, now: u64) -> Result<(), Error> {
        self.pause(now)?;
        let slot = &mut self.slots[context.index()];
        slot.enabled = false;
        slot.ready = false;
        slot.wake = None;
        if self.heap_owner == Some(context) {
            self.heap_owner = None;
        }
        Ok(())
    }

    pub fn wake(&mut self, context: Context) -> Result<(), Error> {
        let slot = &mut self.slots[context.index()];
        if !slot.enabled {
            return Err(Error::Disabled);
        }
        slot.ready = true;
        slot.wake = None;
        Ok(())
    }

    /// Caller atomically rechecks its work queue before parking, then dispatches.
    pub fn sleep(&mut self, context: Context, wake: Option<u64>, now: u64) -> Result<(), Error> {
        self.pause(now)?;
        let slot = &mut self.slots[context.index()];
        if !slot.enabled {
            return Err(Error::Disabled);
        }
        slot.ready = wake.is_some_and(|deadline| deadline <= now);
        slot.wake = if slot.ready { None } else { wake };
        Ok(())
    }

    pub fn pin_heap(&mut self, context: Context) -> bool {
        if !matches!(context, Context::Ui | Context::Background)
            || self.running != Some(context)
            || self.heap_owner.is_some()
        {
            return false;
        }
        self.heap_owner = Some(context);
        true
    }

    pub fn unpin_heap(&mut self, context: Context) -> bool {
        if self.heap_owner != Some(context) {
            return false;
        }
        self.heap_owner = None;
        true
    }

    fn account(&mut self, now: u64) -> Result<(), Error> {
        if now < self.now {
            // Fail closed: a regressed clock cannot grant a fresh CPU allowance.
            self.running = None;
            return Err(Error::TimeRegressed);
        }
        if let Some(energy) = &mut self.energy {
            energy.advance_energy(now, self.running.map(|_| self.now));
        }
        for context in Context::ORDER {
            let slot = &mut self.slots[context.index()];
            let since = (self.running == Some(context)).then_some(self.now);
            if slot.critical {
                slot.advance_energy(now, since);
                if slot.wake.is_some_and(|wake| now >= wake) {
                    slot.wake = None;
                    slot.ready = true;
                }
            } else {
                slot.advance(now, since);
            }
        }
        self.now = now;
        Ok(())
    }

    pub fn pause(&mut self, now: u64) -> Result<(), Error> {
        self.account(now)?;
        self.running = None;
        Ok(())
    }

    /// Resume a selected supervisor continuation after IRQ work. Used when an
    /// EL0 abort must first unwind into the context that owns its Rust stack.
    pub fn resume_continuation(&mut self, context: Context, now: u64) -> Result<(), Error> {
        self.account(now)?;
        if context == Context::Idle || !self.slots[context.index()].enabled {
            return Err(Error::Disabled);
        }
        self.running = Some(context);
        Ok(())
    }

    pub fn has_service_work(&self, now: u64) -> bool {
        [Context::Resident, Context::Interactive, Context::Background]
            .into_iter()
            .any(|context| {
                let slot = &self.slots[context.index()];
                slot.enabled && (slot.ready || slot.wake.is_some_and(|wake| now >= wake))
            })
    }

    pub fn quiescent(&self, context: Context) -> bool {
        let slot = &self.slots[context.index()];
        !slot.enabled || (!slot.ready && slot.wake.is_none() && self.running != Some(context))
    }

    pub fn dispatch(&mut self, now: u64) -> Result<Decision, Error> {
        self.account(now)?;
        if let Some(release) = self.energy_release()
            && !self
                .slots
                .iter()
                .any(|slot| slot.enabled && slot.critical && slot.ready && slot.remaining() != 0)
        {
            let mut deadline = None;
            // No periodic release if all clients are idle. Future wake times
            // are retained and may wake safety/device work before this release.
            for slot in &self.slots {
                if !slot.enabled {
                    continue;
                }
                if slot.ready {
                    earlier(&mut deadline, release);
                    if slot.critical
                        && let Some(reservation) = slot.reservation
                    {
                        let next = slot.window.saturating_add(
                            (slot.spent / reservation.budget_us)
                                .saturating_mul(reservation.period_us),
                        );
                        earlier(&mut deadline, next.max(now.saturating_add(1)));
                    }
                }
                if let Some(wake) = slot.wake {
                    earlier(&mut deadline, wake);
                }
            }
            self.running = None;
            return Ok(Decision {
                context: None,
                deadline_us: deadline,
            });
        }
        let completing_heap = self
            .energy
            .as_ref()
            .is_some_and(|energy| energy.remaining() == 0);
        let context = Context::ORDER
            .into_iter()
            .find(|&candidate| {
                let slot = &self.slots[candidate.index()];
                let blocked_heap = matches!(candidate, Context::Ui | Context::Background)
                    && self.heap_owner.is_some_and(|owner| owner != candidate);
                slot.enabled
                    && slot.ready
                    && (!completing_heap || self.heap_owner == Some(candidate) || slot.critical)
                    && !blocked_heap
                    && (slot.remaining() != 0 || self.heap_owner == Some(candidate))
            })
            .or_else(|| {
                // Reservations protect a responsive UI, not an artificial ceiling
                // on background work while the UI explicitly yields its spare CPU.
                let background = &self.slots[Context::Background.index()];
                (!self.slots[Context::Ui.index()].ready
                    && background.enabled
                    && background.ready
                    && (!completing_heap || self.heap_owner == Some(Context::Background))
                    && self.heap_owner != Some(Context::Ui))
                .then_some(Context::Background)
            });
        let mut deadline = None;
        for candidate in Context::ORDER {
            let slot = &self.slots[candidate.index()];
            if !slot.enabled {
                continue;
            }
            if let Some(wake) = slot.wake {
                earlier(&mut deadline, wake);
            }
            if slot.ready
                && let Some(r) = slot.reservation
            {
                if slot.remaining() == 0 {
                    if let Some(next) = slot.window.checked_add(r.period_us) {
                        earlier(&mut deadline, next);
                    }
                } else if context == Some(candidate)
                    && let Some(next) = now.checked_add(slot.remaining())
                {
                    earlier(&mut deadline, next);
                }
            }
        }
        if let Some(selected) = context {
            if let Some(energy) = &self.energy
                && energy.remaining() != 0
                && let Some(next) = now.checked_add(energy.remaining())
            {
                earlier(&mut deadline, next);
            }
            if self.slots[selected.index()].remaining() == 0
                && let Some(next) = now.checked_add(1_000)
            {
                earlier(&mut deadline, next);
            }
            if self.running != Some(selected) {
                let statistics = &mut self.slots[selected.index()].statistics;
                statistics.dispatches = statistics.dispatches.saturating_add(1);
            }
        }
        self.running = context;
        Ok(Decision {
            context,
            deadline_us: deadline,
        })
    }

    /// The same decision adapter used by real IRQ stack selection. An ordinary
    /// UI continuation stays charged until it explicitly parks; a parked UI
    /// resumes only with credit or an independently observed urgent withdrawal.
    /// Selecting Idle never grants it an executable-work reservation.
    pub fn schedule(&mut self, now: u64, ui_parked: bool, urgent: bool) -> Result<Decision, Error> {
        let mut decision = self.dispatch(now)?;
        if decision.context.is_none() {
            if !ui_parked || urgent {
                self.resume_continuation(Context::Ui, now)?;
                decision.context = Some(Context::Ui);
            } else {
                decision.context = Some(Context::Idle);
            }
        }
        Ok(decision)
    }

    pub fn statistics(&self, context: Context) -> Statistics {
        self.slots[context.index()].statistics
    }
}

fn earlier(current: &mut Option<u64>, candidate: u64) {
    *current = Some(current.map_or(candidate, |value| value.min(candidate)));
}
fn reservation_share(reservation: Reservation) -> u128 {
    (u128::from(reservation.budget_us) * 1_000_000).div_ceil(u128::from(reservation.period_us))
}
