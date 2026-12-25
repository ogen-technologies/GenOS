//! Real VirtIO input/IRQ test before any UI or private credential entry exists.
use core::fmt::Write;
use gen_hal::{InputDevice, InputEvent};
pub fn run(devices: &mut crate::platform::Input) {
    let _ = writeln!(
        crate::console::Console,
        "PC_INPUT: waiting keyboard and pointer"
    );
    let end = crate::timer::microseconds().saturating_add(10_000_000);
    let mut keyboard = false;
    let mut pointer = false;
    while !keyboard || !pointer {
        assert!(
            crate::timer::microseconds() < end,
            "native input delivery deadline"
        );
        match devices.poll() {
            Some(InputEvent::KeyPress(_)) => keyboard = true,
            Some(InputEvent::Touch {
                phase: gen_hal::TouchPhase::Down | gen_hal::TouchPhase::Up,
                ..
            }) => pointer = true,
            _ => {}
        }
        core::hint::spin_loop();
    }
    let _ = writeln!(
        crate::console::Console,
        "PC_INPUT: native keyboard / pointer / PASS"
    );
}
