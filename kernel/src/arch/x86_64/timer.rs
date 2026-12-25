use crate::platform::Interrupts;

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use gen_hal::InterruptController;
static SERVICE_DEADLINE: AtomicU64 = AtomicU64::new(u64::MAX);
static DISPATCH_DEADLINE: AtomicU64 = AtomicU64::new(u64::MAX);
static FRAME_DEADLINE: AtomicU64 = AtomicU64::new(u64::MAX);
static PRESENTATION_DEADLINE: AtomicU64 = AtomicU64::new(u64::MAX);
static DEVICE_DEADLINE: AtomicU64 = AtomicU64::new(u64::MAX);
#[cfg(feature = "native-inference")]
static INFERENCE_DEADLINE: AtomicU64 = AtomicU64::new(u64::MAX);
static MOTION_HZ: AtomicU32 = AtomicU32::new(60);
static UI_ACTIVE: AtomicBool = AtomicBool::new(false);
static INPUT_PENDING: AtomicBool = AtomicBool::new(false);
static FRAME_WAKES: AtomicU64 = AtomicU64::new(0);
static FRAME_LATE_US: AtomicU64 = AtomicU64::new(0);
static FRAME_LATE_MAX_US: AtomicU64 = AtomicU64::new(0);
pub const TIMER_IRQ: u32 = 32;
#[cfg(feature = "device-deadline-selftest")]
#[path = "timer/selftest.rs"]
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

static TSC_HZ: AtomicU64 = AtomicU64::new(1);
static APIC_HZ: AtomicU64 = AtomicU64::new(1);
static TSC_BASE: AtomicU64 = AtomicU64::new(0);
static CALIBRATED: AtomicBool = AtomicBool::new(false);
fn raw_ticks() -> u64 {
    let lo: u32;
    let hi: u32;
    unsafe {
        core::arch::asm!("lfence","rdtsc",out("eax")lo,out("edx")hi,options(nomem,nostack,preserves_flags));
    }
    u64::from(lo) | (u64::from(hi) << 32)
}
pub fn frequency() -> u64 {
    TSC_HZ.load(Ordering::Relaxed)
}
pub fn ticks() -> u64 {
    raw_ticks().saturating_sub(TSC_BASE.load(Ordering::Relaxed))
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
    #[cfg(feature = "native-inference")]
    let deadline = deadline.min(INFERENCE_DEADLINE.load(Ordering::Relaxed));
    if deadline != u64::MAX {
        interval = interval.min(deadline.saturating_sub(now).max(1));
    }

    let count = ((u128::from(interval) * u128::from(APIC_HZ.load(Ordering::Relaxed)))
        / u128::from(frequency().max(1)))
    .clamp(1, u128::from(u32::MAX)) as u32;
    unsafe {
        super::mmio::write32(super::interrupts::APIC + 0x320, TIMER_IRQ);
        super::mmio::write32(super::interrupts::APIC + 0x380, count);
    }
}
struct ClockSample {
    pit: u16,
    apic: u32,
    tsc: u64,
    uncertainty: u64,
}

// Latch PIT channel 2 without stopping it. Reading both bytes from one
// latch is essential when the vCPU can be descheduled between port accesses.
unsafe fn clock_sample() -> ClockSample {
    use super::mmio::{in8, out8, read32};
    let before = raw_ticks();
    unsafe {
        out8(0x43, 0x80);
        let pit = u16::from_le_bytes([in8(0x42), in8(0x42)]);
        let apic = read32(super::interrupts::APIC + 0x390);
        let after = raw_ticks();
        let width = after.saturating_sub(before);
        ClockSample {
            pit,
            apic,
            tsc: before + width / 2,
            uncertainty: width,
        }
    }
}

unsafe fn calibrate(control: u8) -> Option<(u64, u64)> {
    use super::mmio::{in8, out8, write32};
    unsafe {
        out8(0x61, control);
        out8(0x43, 0xb0);
        out8(0x42, 0xff);
        out8(0x42, 0xff);
        write32(super::interrupts::APIC + 0x380, u32::MAX);
        out8(0x61, control | 1);
        let start = clock_sample();
        for _ in 0..50_000 {
            let end = clock_sample();
            // The one-shot terminal output rules out a wrapped observation.
            if in8(0x61) & 32 != 0 {
                return None;
            }
            let pit = u64::from(start.pit.checked_sub(end.pit)?);
            if pit < 11_932 {
                continue;
            }
            let tsc = end.tsc.checked_sub(start.tsc)?;
            let lapic = u64::from(start.apic.checked_sub(end.apic)?);
            // Reject a sample whose time of capture is uncertain by > 1%.
            if tsc < 1_000
                || lapic < 10
                || start.uncertainty.saturating_add(end.uncertainty) > tsc / 100
            {
                return None;
            }
            return Some((tsc.checked_mul(1_193_182)? / pit, lapic * 1_193_182 / pit));
        }
    }
    None
}

/// Establish bounded driver deadlines before controller enumeration. This does
/// not enable interrupts or dispatch the scheduler during device setup.
pub fn early_init() -> Result<(), &'static str> {
    if CALIBRATED.load(Ordering::Acquire) {
        return Ok(());
    }
    unsafe {
        Interrupts::init()?;
        super::mmio::write32(super::interrupts::APIC + 0x3e0, 3);
        super::mmio::write32(super::interrupts::APIC + 0x320, TIMER_IRQ | (1 << 16));
        let control = super::mmio::in8(0x61) & !3;
        let rates = (0..5).find_map(|_| calibrate(control));
        super::mmio::out8(0x61, control);
        let (tsc, apic) = rates.ok_or("PIT clock calibration")?;
        TSC_HZ.store(tsc, Ordering::Relaxed);
        APIC_HZ.store(apic, Ordering::Relaxed);
        TSC_BASE.store(raw_ticks(), Ordering::Relaxed);
    }
    CALIBRATED.store(true, Ordering::Release);
    Ok(())
}
pub fn init() -> Result<(), &'static str> {
    early_init()?;
    rearm();
    super::enable_interrupts();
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
    let flags = super::disable_interrupts();
    if !INPUT_PENDING.swap(false, Ordering::AcqRel) {
        unsafe {
            core::arch::asm!("sti", "hlt", "cli", options(nostack));
        }
    }
    super::restore_interrupts(flags);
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
#[cfg(feature = "native-inference")]
pub fn schedule_inference(deadline_us: Option<u64>) {
    schedule(&INFERENCE_DEADLINE, deadline_us);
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
