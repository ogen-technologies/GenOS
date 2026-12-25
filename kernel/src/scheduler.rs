//! Four fixed, optionally admitted contexts on CPU0. Owners retain independent
//! guarded Rust stacks. Only Background invokes EL0 or accesses the shared
//! application registry; Resident/Interactive receive bounded owned messages.
use crate::{task::Frame, timer};
use core::{
    cell::UnsafeCell,
    sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
};
pub use gen_hal::dispatch::Context;
use gen_hal::dispatch::{Decision, Dispatcher};

#[cfg(feature = "el0-selftest")]
pub mod selftest;

static ENABLED: AtomicBool = AtomicBool::new(false);
static CURRENT: AtomicUsize = AtomicUsize::new(Context::Ui as usize);
static FRAMES: [AtomicUsize; gen_hal::dispatch::CONTEXTS] =
    [const { AtomicUsize::new(0) }; gen_hal::dispatch::CONTEXTS];
static UI_PARKED: AtomicBool = AtomicBool::new(false);
static PARK_EPOCH: AtomicU64 = AtomicU64::new(0);
static PARK_FORCED_LOCK: AtomicU64 = AtomicU64::new(0);
static SWITCHES: AtomicU64 = AtomicU64::new(0);
static EXECUTION: gen_hal::execution::Clock = gen_hal::execution::Clock::new();
struct State(UnsafeCell<Option<Dispatcher>>);
// SAFETY: CPU0 only; every access masks IRQ and no borrow crosses a context switch.
unsafe impl Sync for State {}
static STATE: State = State(UnsafeCell::new(None));
unsafe extern "C" {
    static __service_stack_top: u8;
    static __resident_stack_top: u8;
    static __interactive_stack_top: u8;
    static __idle_stack_top: u8;
    fn scheduler_yield();
}
pub struct InterruptGuard(u64);
impl InterruptGuard {
    pub fn new() -> Self {
        let previous = crate::arch::disable_interrupts();
        Self(previous)
    }
}
impl Drop for InterruptGuard {
    fn drop(&mut self) {
        crate::arch::restore_interrupts(self.0);
    }
}
fn with_dispatch<R>(f: impl FnOnce(&mut Dispatcher) -> R) -> Option<R> {
    let _guard = InterruptGuard::new();
    // SAFETY: the guard excludes all other users; closure cannot return a borrow.
    unsafe { (&mut *STATE.0.get()).as_mut().map(f) }
}
/// # Safety
/// Called once before enabling scheduling. `argument` belongs solely to entry;
/// the linker/MMU provide an exclusive, guarded service stack.
pub unsafe fn start(entry: extern "C" fn(usize) -> !, argument: usize) {
    let _guard = InterruptGuard::new();
    assert!(!enabled());
    let top = (&raw const __service_stack_top) as usize;
    let frame = (top - core::mem::size_of::<Frame>()) as *mut Frame;
    unsafe {
        frame.write(Frame::kernel(entry as usize, argument));
    }
    FRAMES[Context::Background as usize].store(frame as usize, Ordering::Release);
    let idle_top = (&raw const __idle_stack_top) as usize;
    let idle_frame = (idle_top - core::mem::size_of::<Frame>()) as *mut Frame;
    // SAFETY: private guarded idle stack; it neither allocates nor owns services.
    unsafe {
        idle_frame.write(Frame::kernel(idle_entry as *const () as usize, 0));
    }
    FRAMES[Context::Idle as usize].store(idle_frame as usize, Ordering::Release);
    let now = timer::microseconds();
    let mut dispatcher = Dispatcher::new(now, Dispatcher::DEFAULT_RESERVATIONS)
        .expect("fixed scheduling reservations");
    dispatcher
        .configure_required(
            <crate::platform::Active as gen_hal::Platform>::energy_required_reservations(),
        )
        .expect("initial BSP reservations");
    dispatcher.enable(Context::Ui);
    dispatcher
        .install(
            Context::Background,
            Dispatcher::DEFAULT_RESERVATIONS[2],
            false,
            now,
        )
        .expect("Background owner reservation");
    dispatcher.wake(Context::Ui).expect("UI admitted");
    dispatcher.dispatch(now).expect("monotonic scheduler");
    // SAFETY: once, CPU0 under IRQ mask, before enabling the scheduler.
    unsafe {
        *STATE.0.get() = Some(dispatcher);
    }
    ENABLED.store(true, Ordering::Release);
}

/// Install an optional Resident or Interactive owner, initially parked. There
/// is no placeholder loop and no wake until its producer submits real work.
/// # Safety
/// CPU0 supervisor, once for this context. Entry owns argument and must never
/// return. It obeys the allocation, blocking and ownership contract of context.
#[cfg_attr(
    not(feature = "el0-selftest"),
    expect(
        dead_code,
        reason = "current BSPs have no admitted resident or interactive owner"
    )
)]
pub unsafe fn install_context(
    context: Context,
    entry: extern "C" fn(usize) -> !,
    argument: usize,
) -> Result<(), &'static str> {
    let reservation = match context {
        Context::Resident => Dispatcher::DEFAULT_RESERVATIONS[0],
        Context::Interactive => Dispatcher::DEFAULT_RESERVATIONS[1],
        _ => return Err("context is not installable"),
    };
    // SAFETY: this compatibility entry retains the caller's stack ownership
    // contract; it installs best-effort work, never a deadline-critical driver.
    unsafe { install_reserved_context(context, entry, argument, reservation, false) }
}

/// Install the actual owner together with its reviewed reservation. Critical
/// owners must match their BSP declaration before any stack can become runnable.
/// # Safety
/// Same exclusive guarded-stack and owned-message contract as install_context.
#[cfg_attr(not(feature = "el0-selftest"), allow(dead_code))]
pub unsafe fn install_reserved_context(
    context: Context,
    entry: extern "C" fn(usize) -> !,
    argument: usize,
    reservation: gen_hal::dispatch::Reservation,
    critical: bool,
) -> Result<(), &'static str> {
    let _guard = InterruptGuard::new();
    if !enabled() || !matches!(context, Context::Resident | Context::Interactive) {
        return Err("context is not installable");
    }
    if FRAMES[context as usize].load(Ordering::Acquire) != 0 {
        return Err("context already installed");
    }
    with_dispatch(|d| d.install(context, reservation, critical, timer::microseconds()))
        .ok_or("scheduler unavailable")?
        .map_err(|_| "owner reservation refused")?;
    let top = match context {
        Context::Resident => &raw const __resident_stack_top as usize,
        Context::Interactive => &raw const __interactive_stack_top as usize,
        _ => return Err("context is not installable"),
    };
    let frame = (top - core::mem::size_of::<Frame>()) as *mut Frame;
    // SAFETY: exclusive never-used guarded stack associated with this context.
    unsafe {
        frame.write(Frame::kernel(entry as usize, argument));
    }
    FRAMES[context as usize].store(frame as usize, Ordering::Release);
    Ok(())
}

pub fn wake_context(context: Context) -> bool {
    let _guard = InterruptGuard::new();
    if !enabled() {
        return false;
    }
    let awake = with_dispatch(|d| d.wake(context).is_ok()).unwrap_or(false);
    if awake {
        timer::schedule_dispatch(Some(timer::microseconds()));
    }
    awake
}
pub fn wake_service() {
    let _ = wake_context(Context::Background);
}

/// Pure scheduler policy: no board frequency/voltage is inferred from a budget.
pub fn set_energy_saver(enabled: bool) {
    let admitted = enabled && energy_admission().is_ok();
    with_dispatch(|d| {
        d.set_energy_saver(admitted, timer::microseconds())
            .expect("monotonic energy policy")
    });
}
pub fn energy_admission() -> Result<u32, gen_hal::dispatch::EnergyDenial> {
    with_dispatch(|d| d.energy_admission())
        .unwrap_or(Err(gen_hal::dispatch::EnergyDenial::Unspecified))
}
/// Only called by the UI at its safe point after security retirement. IRQ and
/// terminal hardware progress retain their own deadlines and are not throttled.
pub fn ordinary_ui_release() -> Option<u64> {
    with_dispatch(|d| {
        d.admit_ui(timer::microseconds())
            .expect("monotonic energy budget")
    })
    .flatten()
}
pub fn energy_statistics() -> Option<gen_hal::dispatch::Statistics> {
    with_dispatch(|d| d.energy_statistics()).flatten()
}
pub fn assistant_budget() -> gen_system::assistant::Budget {
    let mut budget = <crate::platform::Active as gen_hal::Platform>::assistant_budget();
    let Some(owner) = with_dispatch(|d| d.owner_reservation(Context::Background)).flatten() else {
        return gen_system::assistant::Budget::UNAVAILABLE;
    };
    let millis = (u128::from(owner.reservation.budget_us) * 1_000
        / u128::from(owner.reservation.period_us))
    .min(1_000) as u16;
    budget.cpu_millis_per_second = budget.cpu_millis_per_second.min(millis);
    budget.max_step_us = budget.max_step_us.min(
        owner
            .reservation
            .budget_us
            .min(u64::from(gen_system::assistant::MAX_STEP_US)) as u32,
    );
    budget
}

/// Park only at an ordinary UI safe point. WFI owns a separate guarded stack;
/// no sleeping wall-clock time is mistaken for UI CPU consumption.
pub fn park_ui(wake_us: Option<u64>) {
    assert_eq!(current_context(), Context::Ui);
    {
        let _guard = InterruptGuard::new();
        PARK_EPOCH.store(crate::service::epoch(), Ordering::Relaxed);
        PARK_FORCED_LOCK.store(crate::service::forced_lock_epoch(), Ordering::Relaxed);
        with_dispatch(|d| {
            d.sleep(Context::Ui, wake_us, timer::microseconds())
                .expect("UI safe-point clock")
        });
        UI_PARKED.store(true, Ordering::Release);
    }
    // SAFETY: the UI owns its saved frame; no borrow survives this call.
    unsafe {
        scheduler_yield();
    }
    UI_PARKED.store(false, Ordering::Release);
}
extern "C" fn idle_entry(_: usize) -> ! {
    loop {
        timer::wait();
    }
}

pub fn sleep_context(context: Context, delay_us: Option<u64>, can_sleep: impl FnOnce() -> bool) {
    {
        let _guard = InterruptGuard::new();
        assert_eq!(
            current_context(),
            context,
            "only the owner may park its context"
        );
        if !can_sleep() {
            return;
        }
        let now = timer::microseconds();
        let deadline = delay_us.map(|delay| now.saturating_add(delay));
        with_dispatch(|d| {
            d.sleep(context, deadline, now)
                .expect("monotonic scheduler");
            d.wake(Context::Ui).expect("UI admitted");
        });
    }
    // Wake after the atomic work recheck stays pending across this yield.
    unsafe {
        scheduler_yield();
    }
}
pub fn sleep_service(delay_us: Option<u64>, can_sleep: impl FnOnce() -> bool) {
    sleep_context(Context::Background, delay_us, can_sleep);
}

pub fn run_service() -> bool {
    if !enabled() {
        return false;
    }
    {
        let _guard = InterruptGuard::new();
        let now = timer::microseconds();
        let work = with_dispatch(|d| {
            if !d.has_service_work(now) {
                return false;
            }
            d.sleep(Context::Ui, None, now)
                .expect("monotonic scheduler");
            true
        })
        .unwrap_or(false);
        if !work {
            return false;
        }
        PARK_EPOCH.store(crate::service::epoch(), Ordering::Relaxed);
        PARK_FORCED_LOCK.store(crate::service::forced_lock_epoch(), Ordering::Relaxed);
        UI_PARKED.store(true, Ordering::Release);
    }
    let before = SWITCHES.load(Ordering::Relaxed);
    unsafe {
        scheduler_yield();
    }
    UI_PARKED.store(false, Ordering::Release);
    SWITCHES.load(Ordering::Relaxed) != before
}
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}
pub fn current_context() -> Context {
    match CURRENT.load(Ordering::Relaxed) {
        0 => Context::Ui,
        1 => Context::Resident,
        2 => Context::Interactive,
        3 => Context::Background,
        4 => Context::Idle,
        _ => unreachable!("fixed context index"),
    }
}
pub fn service_context() -> bool {
    current_context() == Context::Background
}
pub fn switches() -> u64 {
    SWITCHES.load(Ordering::Relaxed)
}

/// Terminal UI transition. Owners must acknowledge their shutdown before this;
/// charge-only mode must not retain resident DMA, callbacks or future wakes.
pub fn retire_service() {
    let _guard = InterruptGuard::new();
    assert_eq!(current_context(), Context::Ui);
    with_dispatch(|d| {
        assert!(
            d.quiescent(Context::Resident) && d.quiescent(Context::Interactive),
            "resident services must be stopped before terminal handoff"
        );
        d.pause(timer::microseconds()).expect("monotonic scheduler");
    });
    ENABLED.store(false, Ordering::Release);
    timer::schedule_dispatch(None);
    timer::schedule_service(None);
}
/// Background CPU ticks, excluding UI/Resident/Interactive and IRQ time.
pub fn execution_ticks() -> u64 {
    let _guard = InterruptGuard::new();
    let now = timer::ticks();
    if enabled() { EXECUTION.ticks(now) } else { now }
}

fn pause_accounting() {
    if service_context() {
        EXECUTION.suspend(timer::ticks());
    }
    with_dispatch(|d| d.pause(timer::microseconds()).expect("monotonic scheduler"));
}
fn select(frame: usize) -> usize {
    FRAMES[current_context() as usize].store(frame, Ordering::Release);
    let now = timer::microseconds();
    let decision = with_dispatch(|d| {
        let urgent = crate::service::epoch() != PARK_EPOCH.load(Ordering::Relaxed)
            || crate::service::forced_lock_epoch() != PARK_FORCED_LOCK.load(Ordering::Relaxed)
            || <crate::platform::Active as gen_hal::Platform>::maintenance_pending();
        d.schedule(now, UI_PARKED.load(Ordering::Acquire), urgent)
            .expect("monotonic kernel decision")
    })
    .expect("enabled scheduler state");
    // A genuinely parked UI has no arbitrary continuation to run without CPU
    // credit. Idle keeps running=None and owns no renderer/service state.
    let Decision {
        context,
        deadline_us,
    } = decision;
    let target = context.unwrap_or(Context::Idle);
    timer::schedule_dispatch(deadline_us);
    if current_context() != target {
        SWITCHES.fetch_add(1, Ordering::Relaxed);
    }
    CURRENT.store(target as usize, Ordering::Release);
    if target == Context::Background {
        EXECUTION.resume(timer::ticks());
    }
    let next = FRAMES[target as usize].load(Ordering::Acquire);
    assert_ne!(next, 0, "selected context must have a saved frame");
    if target == Context::Background && user_interrupt(unsafe { &mut *(next as *mut Frame) }) {
        0
    } else {
        next
    }
}

/// IRQ entry is serialized by exception entry. Device handlers never receive a
/// reference to a service, and elapsed IRQ time is excluded before selection.
pub fn interrupt(frame: &mut Frame) -> usize {
    if !enabled() {
        timer::interrupt();
        return if user_interrupt(frame) {
            0
        } else {
            frame as *mut Frame as usize
        };
    }
    pause_accounting();
    timer::interrupt();
    if user_interrupt(frame) {
        // Unwind EL0 into its owning Background stack before another context.
        with_dispatch(|d| {
            d.resume_continuation(Context::Background, timer::microseconds())
                .expect("Background admitted")
        });
        EXECUTION.resume(timer::ticks());
        return 0;
    }
    with_dispatch(|d| d.wake(Context::Ui).expect("UI admitted"));
    select(frame as *mut Frame as usize)
}
fn user_interrupt(frame: &mut Frame) -> bool {
    #[cfg(all(target_arch = "x86_64", feature = "native-inference"))]
    if crate::inference::active() {
        return crate::inference::interrupt(frame);
    }
    crate::task::interrupt(frame.status)
}
#[unsafe(no_mangle)]
extern "C" fn scheduler_switch(frame: usize) -> usize {
    if !enabled() {
        return frame;
    }
    pause_accounting();
    select(frame)
}
