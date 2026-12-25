//! Functional deadline/IRQ proof on disposable q35, outside a graphical frame.
use super::*;
use core::fmt::Write;
pub fn run() {
    super::super::pixel_context::check_interrupt();
    set_ui_active(false);
    {
        let _guard = crate::scheduler::InterruptGuard::new();
        let now = microseconds();
        schedule_service(Some(now + 100_000));
        schedule_frame(Some(now + 200_000));
        schedule_presentation(Some(now + 300_000));
        schedule_device(Some(now + 5_000));
        assert!(SERVICE_DEADLINE.load(Ordering::Relaxed) != u64::MAX);
        assert!(FRAME_DEADLINE.load(Ordering::Relaxed) != u64::MAX);
        assert!(PRESENTATION_DEADLINE.load(Ordering::Relaxed) != u64::MAX);
        assert!(DEVICE_DEADLINE.load(Ordering::Relaxed) != u64::MAX);
    }
    let start = microseconds();
    for slot in [
        &DEVICE_DEADLINE,
        &SERVICE_DEADLINE,
        &FRAME_DEADLINE,
        &PRESENTATION_DEADLINE,
    ] {
        while slot.load(Ordering::Relaxed) != u64::MAX {
            assert!(microseconds().saturating_sub(start) < 2_000_000);
            wait();
        }
    }
    let _ = writeln!(
        crate::console::Console,
        "DEVICE_DEADLINE: x86 independent owners / APIC expiry / PASS"
    );
}
