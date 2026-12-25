//! Disposable QEMU verification of independent maintenance wakes. No device I/O.
use super::*;
use core::fmt::Write;

pub fn run() {
    set_ui_active(false);
    // A device wake must neither replace nor cancel any existing owner. Check
    // each possible earlier owner with IRQ masked across CVAL inspection.
    for schedule_other in [schedule_service, schedule_frame, schedule_presentation] {
        let guard = crate::scheduler::InterruptGuard::new();
        let now = microseconds();
        schedule_other(Some(now + 100_000));
        schedule_device(Some(now + 200_000));
        let compare: u64;
        unsafe {
            asm!("mrs {}, cntp_cval_el0", out(reg) compare, options(nomem, nostack));
        }
        assert!(compare <= gen_graphics::pacing::deadline_ticks(now + 100_000, frequency()));
        schedule_device(None);
        assert!(
            SERVICE_DEADLINE.load(Ordering::Relaxed) != u64::MAX
                || FRAME_DEADLINE.load(Ordering::Relaxed) != u64::MAX
                || PRESENTATION_DEADLINE.load(Ordering::Relaxed) != u64::MAX
        );
        schedule_other(None);
        drop(guard);
    }
    // Exercise real WFI/IRQ expiration with all four independent deadlines.
    // These are functional bounds, not a wall-time performance benchmark.
    let start = microseconds();
    schedule_device(Some(start + 5_000));
    schedule_service(Some(start + 100_000));
    schedule_frame(Some(start + 200_000));
    schedule_presentation(Some(start + 300_000));
    let slots = [
        &DEVICE_DEADLINE,
        &SERVICE_DEADLINE,
        &FRAME_DEADLINE,
        &PRESENTATION_DEADLINE,
    ];
    let mut wakes = 0;
    for slot in slots {
        while slot.load(Ordering::Relaxed) != u64::MAX {
            assert!(microseconds().saturating_sub(start) < 2_000_000);
            wait();
            wakes += 1;
        }
    }
    assert!(wakes > 0);
    // Cancellation disarms only the device slot, even after a prior expiration.
    schedule_device(Some(microseconds() + 100_000));
    schedule_device(None);
    assert_eq!(DEVICE_DEADLINE.load(Ordering::Relaxed), u64::MAX);
    reset_wake_stats();
    let _ = writeln!(
        crate::console::Console,
        "DEVICE_DEADLINE_PASS owners=4 idle=true cancellation=true"
    );
}
