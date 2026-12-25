//! Instrumentation of the real kernel loop; no alternate render/charge engine.
use core::sync::atomic::Ordering;
use gen_hal::power::Preparation;
use ogen_t40_port::{eta6963::Sensors, runtime_trial::Observation};
pub const ENABLED: bool = super::native_scene::TRIAL;
pub const RELEASE_CAPABLE: bool = cfg!(feature = "release-qualification");
pub fn extended() -> bool {
    #[cfg(feature = "release-qualification")]
    {
        crate::supervision::active()
    }
    #[cfg(not(feature = "release-qualification"))]
    {
        false
    }
}
pub fn closure() -> bool {
    #[cfg(feature = "release-qualification")]
    {
        crate::supervision::closure()
    }
    #[cfg(not(feature = "release-qualification"))]
    {
        false
    }
}
pub fn boot_limit_seconds() -> u64 {
    if closure() { 90 } else { 660 }
}
pub fn enabled() -> bool {
    ENABLED || extended()
}
static mut DATA: Option<Observation> = None;
static mut PHASE: usize = 0;
static mut ILLUMINATED: bool = false;
static mut SWITCHED: u64 = 0;
static mut EVENTS: u8 = 0;
static SERVICE_CLOSED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static FAULT_EXPORT_READY: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

/// The first actual runtime episode proves that mappings, the public USB
/// handoff validation and the inherited recovery watchdog were initialized.
/// Faults before this boundary retain the existing no-I/O halt behavior.
pub(super) fn fault_export_ready() -> bool {
    extended() && FAULT_EXPORT_READY.load(Ordering::Acquire)
}
// Three fixed phase summaries: downs, releases, system buttons and last input
// timestamp. No coordinates, keys or trajectories; no per-event trace writes.
static mut INPUTS: [[u64; 4]; 3] = [[0; 4]; 3];

pub fn failed(code: u8, elapsed_us: u64) {
    if enabled() {
        super::trace::record(0x498, u64::from(code), elapsed_us);
    }
}
/// Only the immutable full-release qualification may export after this
/// terminal boundary. The service has erased keys/tasks/private projections;
/// a failed flush remains a failed flush and cannot grant a power handoff.
pub fn service_closed(durable: bool) {
    if extended() {
        SERVICE_CLOSED.store(true, Ordering::Release);
        super::trace::record(0x4f2, u64::from(durable), u64::from(!durable));
    }
}
pub fn service_sealed() {
    if extended() {
        SERVICE_CLOSED.store(true, Ordering::Release);
        super::trace::record(0x4f4, 1, 0);
    }
}
pub(super) fn input(event: gen_hal::InputEvent) {
    if !enabled() {
        return;
    }
    let index = match event {
        gen_hal::InputEvent::Touch {
            phase: gen_hal::TouchPhase::Down,
            ..
        } => 0,
        gen_hal::InputEvent::Touch {
            phase: gen_hal::TouchPhase::Up,
            ..
        } => 1,
        gen_hal::InputEvent::SystemButton(_) => 2,
        _ => return,
    };
    // SAFETY: the input bridge and all phase transitions run on main only.
    unsafe {
        if PHASE >= 3 {
            return;
        }
        INPUTS[PHASE][index] = INPUTS[PHASE][index].saturating_add(1);
        INPUTS[PHASE][3] = relative(super::super::ticks());
    }
}

pub fn event(event: u8, elapsed_us: u64) {
    if !enabled() {
        return;
    }
    // SAFETY: qualification hooks, observation and illumination run on main.
    unsafe {
        if event != EVENTS + 1 || event > 3 {
            return;
        }
        EVENTS = event;
        PHASE = usize::from(event.min(2));
    }
    FAULT_EXPORT_READY.store(true, Ordering::Release);
    super::trace::record(
        0x490 + u32::from(event),
        elapsed_us,
        super::display::presentations(),
    );
}
pub(super) fn illumination(on: bool, at: u64) {
    if !enabled() {
        return;
    }
    unsafe {
        if ILLUMINATED != on {
            ILLUMINATED = on;
            SWITCHED = at;
            super::trace::record(0x49a + PHASE as u32, u64::from(on), relative(at));
        }
    }
}
fn relative(tick: u64) -> u64 {
    tick.saturating_sub(super::super::START.load(Ordering::Relaxed))
}
pub fn enter_charge_only() {
    if !enabled() {
        return;
    }
    // Main owner only. Shutdown already retired the GPU and darkened the
    // panel. This boundary separates the fresh headless samples from wake.
    unsafe {
        PHASE = 3;
        ILLUMINATED = false;
        SWITCHED = super::super::ticks();
        super::trace::record(0x49d, 0, relative(SWITCHED));
    }
}
pub fn finish_charge_only(display: &mut super::display::Display, elapsed_us: u64) -> ! {
    let due = if extended() && !closure() {
        60_000_000
    } else {
        8_000_000
    };
    let completed =
        unsafe { EVENTS == 3 && PHASE == 3 } && (due..=due + 1_000_000).contains(&elapsed_us);
    if completed {
        unsafe { EVENTS = 4 };
    }
    super::trace::record(0x4d2, elapsed_us, u64::from(completed));
    finish(display, false)
}
pub(super) fn observe(sample: Option<Sensors>) {
    if !enabled() {
        return;
    }
    let Some(sample) = sample else {
        return;
    };
    unsafe {
        if ILLUMINATED != (PHASE == 0 || PHASE == 2)
            || sample.observed_at < SWITCHED.saturating_add(super::super::HZ / 5)
        {
            return;
        }
        let slot = &raw mut DATA;
        (&mut *slot)
            .get_or_insert_with(|| {
                if extended() && !closure() {
                    Observation::extended()
                } else {
                    Observation::default()
                }
            })
            .sample(PHASE, sample);
    }
}

pub fn finish(display: &mut super::display::Display, retired: bool) -> ! {
    use crate::arch::aarch64::timer;
    // Never expose a report over a live service or abandon an active Rust
    // stack. Closure is distinct from durability: a negative terminal report
    // can explain a failed flush/retirement without pretending it succeeded.
    if extended() && !retired && !SERVICE_CLOSED.load(Ordering::Acquire) {
        super::trace::record(0x498, 7, 0);
        super::reset_to_fastboot();
    }
    if extended() {
        crate::scheduler::retire_service();
        // A failed device drain may have released the Recovery latch before
        // terminal charge-only entry. Re-arm it through its existing deferred
        // owner before waiting for USB; never compete for a WACS response.
        super::boot_guard::cancel();
    }
    let mut ready = retired;
    if !retired {
        // Same drains, bounded cleanup. This path reports failure even if
        // cleanup succeeds; an incomplete episode can never be promoted.
        let mut gpu = gen_hal::display::Drain::default();
        let mut charger = gen_hal::power::Drain::default();
        for _ in 0..4096 {
            match super::boot_guard::progress() {
                Ok(true) => super::system_charge::progress(),
                Ok(false) => {}
                Err(_) => break,
            }
            super::feed();
            let now = timer::microseconds();
            let b = charger.poll(gen_system::power::Action::Restart, now, |_, _| {
                super::system_charge::prepare()
            });
            // The charger sampler and the GPU rail share WACS2. Stop the
            // sampler before starting electrical GPU retirement, also on a
            // negative diagnostic path. Keep the rescue latch armed.
            let a = if b == Preparation::Ready {
                gpu.poll(display, now)
            } else {
                gen_graphics::supervisor::Recovery::Pending
            };
            if b == Preparation::Ready && super::boot_guard::armed() {
                if a == gen_graphics::supervisor::Recovery::Ready {
                    ready = true;
                    break;
                }
                if a == gen_graphics::supervisor::Recovery::Unavailable {
                    // Preserve the lost GPU and its surfaces in quarantine,
                    // but finish the independent electrical cleanup before a
                    // negative numeric report over PIO USB (no GPU DMA).
                    break;
                }
            }
            if b == Preparation::Failed {
                break;
            }
            timer::schedule_presentation(Some(now.saturating_add(1000)));
            timer::schedule_device(super::system_charge::next_deadline_us());
            timer::wait();
        }
    }
    let charging = super::system_charge::close_trial();
    // Service has relinquished I2C; no deferred callback should resume it.
    timer::schedule_device(None);
    timer::schedule_presentation(None);
    display.trial_evidence();
    // Six bounded records, within the accounted 192-record report capacity.
    for (i, values) in unsafe { INPUTS }.into_iter().enumerate() {
        let tag = 0x4c8 + i as u32 * 2;
        super::trace::record(tag, values[0], values[1]);
        super::trace::record(tag + 1, values[2], values[3]);
    }
    let slot = &raw const DATA;
    let data = unsafe { &*slot };
    let valid = data.as_ref().is_some_and(|o| !o.failed);
    if let Some(data) = data {
        for (i, w) in data.windows.iter().enumerate() {
            let tag = 0x4a0 + i as u32 * 8;
            super::trace::record(tag, u64::from(w.count), relative(w.first));
            super::trace::record(
                tag + 1,
                relative(w.last),
                u64::from(w.voltage[0]) | u64::from(w.voltage[1]) << 16,
            );
            super::trace::record(
                tag + 2,
                w.temperature[0] as i64 as u64,
                w.temperature[1] as i64 as u64,
            );
            super::trace::record(
                tag + 3,
                w.current[0] as i64 as u64,
                w.current[1] as i64 as u64,
            );
            super::trace::record(tag + 4, w.current_sum as u64, 0);
            // Fresh charger state for EVERY accepted measurement. Four extra
            // records within the accounted 192-record public report capacity.
            super::trace::record(
                tag + 5,
                u64::from(w.status_and)
                    | u64::from(w.status_or) << 8
                    | u64::from(w.fault_or) << 16
                    | u64::from(w.input_valid) << 24,
                u64::from(w.count),
            );
        }
    }
    super::trace::record(0x4e2, u64::from(super::boot_guard::armed()), 0);
    let (count, bytes, maximum) = super::trace::commit_stats();
    super::trace::record(0x485, count, bytes);
    super::trace::record(0x486, maximum, super::super::HZ);
    super::recovery_trial::record();
    super::trace::record(
        0x490,
        if closure() {
            5
        } else if extended() {
            4
        } else {
            3
        },
        if extended() { boot_limit_seconds() } else { 45 },
    );
    if extended() {
        super::trace::record(
            0x4f1,
            data.as_ref().map_or(0, |o| o.max_gap),
            if closure() { 34 } else { 600 },
        );
        let writes = super::display_update::write_counts();
        super::trace::record(0x4f3, writes[0], writes[1]);
    }
    super::trace::record(
        0x494,
        u64::from(retired || unsafe { EVENTS == 4 && PHASE == 3 })
            | u64::from(ready) << 1
            | u64::from(charging) << 2
            | u64::from(valid) << 3,
        unsafe { u64::from(EVENTS) },
    );
    super::usb_diag::runtime_report(display)
}
