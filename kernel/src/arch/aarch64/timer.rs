use crate::platform::Interrupts;
use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use gen_hal::InterruptController;
static SERVICE_DEADLINE: AtomicU64 = AtomicU64::new(u64::MAX);
static DISPATCH_DEADLINE: AtomicU64 = AtomicU64::new(u64::MAX);
static FRAME_DEADLINE: AtomicU64 = AtomicU64::new(u64::MAX);
static PRESENTATION_DEADLINE: AtomicU64 = AtomicU64::new(u64::MAX);
static DEVICE_DEADLINE: AtomicU64 = AtomicU64::new(u64::MAX);
static MOTION_HZ: AtomicU32 = AtomicU32::new(60);
static UI_ACTIVE: AtomicBool = AtomicBool::new(false);
static INPUT_PENDING: AtomicBool = AtomicBool::new(false);
static FRAME_WAKES: AtomicU64 = AtomicU64::new(0);
static FRAME_LATE_US: AtomicU64 = AtomicU64::new(0);
static FRAME_LATE_MAX_US: AtomicU64 = AtomicU64::new(0);
pub const TIMER_IRQ: u32 = 30;
#[cfg(feature = "device-deadline-selftest")]
pub mod selftest;

/// Hardware wake lateness, separately from the UI's time spent before rendering.
pub fn wake_stats() -> (u64, u64, u64) {
    let _guard = crate::scheduler::InterruptGuard::new();
    let count = FRAME_WAKES.load(Ordering::Relaxed);
    (
        count,
        FRAME_LATE_US.load(Ordering::Relaxed) / count.max(1),
        FRAME_LATE_MAX_US.load(Ordering::Relaxed),
    )
}
pub fn reset_wake_stats() {
    let _guard = crate::scheduler::InterruptGuard::new();
    FRAME_WAKES.store(0, Ordering::Relaxed);
    FRAME_LATE_US.store(0, Ordering::Relaxed);
    FRAME_LATE_MAX_US.store(0, Ordering::Relaxed);
}

pub fn frequency() -> u64 {
    let value: u64;
    // SAFETY: architectural read permitted at EL1.
    unsafe {
        asm!("mrs {}, cntfrq_el0", out(reg) value, options(nomem, nostack, preserves_flags));
    }
    value
}
pub fn ticks() -> u64 {
    let value: u64;
    // SAFETY: EL2 startup enables physical counter access if entered at EL2.
    unsafe {
        asm!("isb", "mrs {}, cntpct_el0", out(reg) value, options(nomem, nostack, preserves_flags));
    }
    value
}
pub fn seconds() -> u64 {
    ticks() / frequency().max(1)
}
pub fn milliseconds() -> u64 {
    let frequency = frequency().max(1);
    let ticks = ticks();
    (ticks / frequency).saturating_mul(1000) + (ticks % frequency) * 1000 / frequency
}
pub fn set_ui_active(active: bool) {
    if UI_ACTIVE.swap(active, Ordering::Relaxed) != active {
        rearm();
    }
}

fn rearm() {
    // A nested IRQ must not replace an earlier service/frame deadline between
    // selecting the compare value and programming the architectural timer.
    let _guard = crate::scheduler::InterruptGuard::new();
    let now = ticks();
    let mut interval = (frequency()
        / if UI_ACTIVE.load(Ordering::Relaxed) {
            u64::from(MOTION_HZ.load(Ordering::Relaxed))
        } else {
            32
        })
    .max(1);
    let deadline = FRAME_DEADLINE
        .load(Ordering::Relaxed)
        .min(SERVICE_DEADLINE.load(Ordering::Relaxed))
        .min(DISPATCH_DEADLINE.load(Ordering::Relaxed))
        .min(PRESENTATION_DEADLINE.load(Ordering::Relaxed))
        .min(DEVICE_DEADLINE.load(Ordering::Relaxed));
    if deadline != u64::MAX {
        interval = interval.min(deadline.saturating_sub(now).max(1));
    }
    let compare = now.saturating_add(interval);
    // Program an absolute compare: emulation or preemption between calculating
    // a relative interval and writing TVAL must not postpone the deadline.
    // SAFETY: kernel owns the EL1 physical timer.
    unsafe {
        asm!("msr cntp_cval_el0, {compare}", "msr cntp_ctl_el0, {enabled}", "isb",
            compare = in(reg) compare, enabled = in(reg) 1u64, options(nostack, preserves_flags));
    }
}
pub fn init() -> Result<(), &'static str> {
    if frequency() < 32 || frequency() / 32 > i32::MAX as u64 {
        return Err("unsupported physical timer frequency");
    }
    // SAFETY: supervisor initialized memory and vectors, on CPU0 with IRQ masked.
    unsafe {
        Interrupts::init()?;
    }
    rearm();
    // SAFETY: vectors, stack, distributor, and timer are initialized.
    unsafe {
        asm!("msr daifclr, #2", options(nostack, preserves_flags));
    }
    Ok(())
}
pub fn interrupt() {
    let acknowledge = Interrupts::acknowledge();
    if acknowledge & 0xffffff == TIMER_IRQ {
        INPUT_PENDING.store(true, Ordering::Release);
        let deadline = FRAME_DEADLINE.load(Ordering::Relaxed);
        let now = ticks();
        if now >= deadline {
            let late = ticks_to_microseconds(now.saturating_sub(deadline));
            FRAME_WAKES.fetch_add(1, Ordering::Relaxed);
            FRAME_LATE_US.fetch_add(late, Ordering::Relaxed);
            FRAME_LATE_MAX_US.fetch_max(late, Ordering::Relaxed);
            FRAME_DEADLINE.store(u64::MAX, Ordering::Relaxed);
        }
        if now >= SERVICE_DEADLINE.load(Ordering::Relaxed) {
            SERVICE_DEADLINE.store(u64::MAX, Ordering::Relaxed);
        }
        if now >= DISPATCH_DEADLINE.load(Ordering::Relaxed) {
            DISPATCH_DEADLINE.store(u64::MAX, Ordering::Relaxed);
        }
        if now >= PRESENTATION_DEADLINE.load(Ordering::Relaxed) {
            PRESENTATION_DEADLINE.store(u64::MAX, Ordering::Relaxed);
        }
        if now >= DEVICE_DEADLINE.load(Ordering::Relaxed) {
            DEVICE_DEADLINE.store(u64::MAX, Ordering::Relaxed);
        }
        rearm();
    } else if <crate::platform::Active as gen_hal::Platform>::network_interrupt(
        acknowledge & 0xffffff,
    ) {
        crate::service::wake_network();
    } else if <crate::platform::Active as gen_hal::Platform>::interrupt(acknowledge & 0xffffff) {
        INPUT_PENDING.store(true, Ordering::Release);
    }
    Interrupts::finish(acknowledge);
}
pub fn wait() {
    // SAFETY: CPU0 main loop, IRQs enabled on entry. Mask around the pending
    // check/WFI pair so an input IRQ cannot be consumed just before sleeping.
    // WFI wakes for a pending IRQ even while masked; unmasking then delivers it.
    unsafe {
        asm!("msr daifset, #2", options(nostack, preserves_flags));
        if !INPUT_PENDING.swap(false, Ordering::AcqRel) {
            asm!("dsb sy", "wfi", options(nostack, preserves_flags));
        }
        asm!("msr daifclr, #2", options(nostack, preserves_flags));
    }
}

pub fn ticks_to_microseconds(ticks: u64) -> u64 {
    let hz = frequency().max(1);
    (ticks / hz).saturating_mul(1_000_000) + (ticks % hz) * 1_000_000 / hz
}
pub fn microseconds() -> u64 {
    ticks_to_microseconds(ticks())
}

pub fn set_motion_hz(hz: u32) {
    if matches!(hz, 30 | 60 | 90 | 120) && MOTION_HZ.swap(hz, Ordering::Relaxed) != hz {
        rearm();
    }
}

pub fn schedule_frame(deadline_us: Option<u64>) {
    schedule(&FRAME_DEADLINE, deadline_us);
}

pub fn schedule_service(deadline_us: Option<u64>) {
    schedule(&SERVICE_DEADLINE, deadline_us);
}

pub fn schedule_dispatch(deadline_us: Option<u64>) {
    schedule(&DISPATCH_DEADLINE, deadline_us);
}

pub fn schedule_presentation(deadline_us: Option<u64>) {
    schedule(&PRESENTATION_DEADLINE, deadline_us);
}

pub fn schedule_device(deadline_us: Option<u64>) {
    schedule(&DEVICE_DEADLINE, deadline_us);
}

fn schedule(slot: &AtomicU64, deadline_us: Option<u64>) {
    let deadline = deadline_us.map_or(u64::MAX, |us| {
        gen_graphics::pacing::deadline_ticks(us, frequency())
    });
    let _guard = crate::scheduler::InterruptGuard::new();
    if slot.swap(deadline, Ordering::Relaxed) != deadline {
        rearm();
    }
}
