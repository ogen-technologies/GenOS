//! Terminal headless maintenance: the UI/service cannot resume on this boot.
//! Cold entry happens before entropy, storage and application initialization;
//! warm entry requires the normal durable power handshake and GPU retirement.
use crate::{arch::cpu::timer, console::Console, platform, power, scheduler};
use core::fmt::Write;
use gen_hal::{DisplayDevice, InputDevice, InputEvent, Platform, SystemButton};
use gen_system::power::{
    Action, Failure,
    charging::{Decision, Session},
};

fn fault(display: &mut platform::Display, retired: bool) -> ! {
    let _ = writeln!(Console, "CHARGE_ONLY: maintenance fault");
    #[cfg(feature = "runtime-lab")]
    if retired && platform::Active::runtime_qualification() {
        platform::Active::qualification_failed(
            ogen_device_lab_agent::runtime::Failure::HeadlessMaintenance as u8,
            timer::microseconds(),
        );
        // Warm entry already consumed the durable service acknowledgement,
        // retired that task and drained DMA. A failure report may now leave
        // over the fixed public USB endpoint, never while storage is active.
        platform::Active::finish_qualification(display, false);
    }
    #[cfg(not(feature = "runtime-lab"))]
    let _ = (display, retired);
    let _ = platform::Active::charge_only_fault();
    crate::halt()
}

pub fn run(
    display: &mut platform::Display,
    input: &mut Option<platform::Input>,
    retired: bool,
) -> ! {
    if !platform::Active::charge_only_supported() {
        fault(display, false);
    }
    scheduler::retire_service();
    timer::set_ui_active(false);
    timer::schedule_frame(None);
    timer::schedule_presentation(None);
    if retired {
        // Only request resumption of the healthy, stopped resident owner.
        // Actual bus work remains in Platform::progress with IRQs enabled.
        platform::Active::cancel_power();
    } else {
        let mut drain = gen_hal::display::Drain::default();
        loop {
            let now = timer::microseconds();
            match drain.poll(display, now) {
                gen_graphics::supervisor::Recovery::Ready => break,
                gen_graphics::supervisor::Recovery::Unavailable => fault(display, false),
                gen_graphics::supervisor::Recovery::Pending => {}
            }
            platform::Active::progress();
            timer::schedule_device(platform::Active::next_maintenance_us());
            timer::schedule_presentation(Some(now.saturating_add(1000)));
            timer::wait();
        }
        timer::schedule_presentation(None);
    }
    // Retirement proves CPU ownership before sanitizing the scanout. A
    // platform without a physical backlight (RAMFB) still needs black pixels;
    // native presenters also erase their spare buffers through this contract.
    if !display.cpu_available() || display.display_failed() {
        fault(display, false);
    }
    display.surface().pixels().fill(0);
    display.present_cover(true);
    if display.display_failed() {
        fault(display, false);
    }
    platform::Active::enter_charge_only();
    #[cfg(feature = "runtime-lab")]
    let qualification_began = timer::microseconds();
    // Discard gestures already queued before the irreversible mode change.
    if let Some(input) = input {
        for _ in 0..256 {
            if input.poll().is_none() {
                break;
            }
        }
    }
    let _ = writeln!(
        Console,
        "CHARGE_ONLY: ready / storage closed / display retired"
    );
    let mut session = Session::new(timer::microseconds());
    let mut pending: Option<(Action, bool, gen_hal::power::Drain)> = None;
    loop {
        platform::Active::progress();
        let now = timer::microseconds();
        #[cfg(feature = "runtime-lab")]
        if platform::Active::qualification_charge_only()
            && now.saturating_sub(qualification_began)
                >= platform::Active::qualification_charge_only_us()
        {
            platform::Active::finish_charge_only_qualification(
                display,
                now.saturating_sub(qualification_began),
            );
            // A diagnostic callback must terminate; never continue silently
            // into an unbounded qualification if its implementation returns.
            fault(display, true);
        }
        let mut held = false;
        if let Some(input) = input {
            for _ in 0..256 {
                let Some(event) = input.poll() else {
                    break;
                };
                held |= event == InputEvent::SystemButton(SystemButton::PowerMenu);
            }
        }
        if pending.is_none() {
            let decision = session.poll(now, platform::Active::charge_only_supply(), held);
            let action = match decision {
                Decision::Wait => None,
                Decision::Shutdown => Some(Action::Shutdown),
                Decision::Restart | Decision::Fault => Some(Action::Restart),
            };
            if let Some(action) = action {
                pending = Some((
                    action,
                    decision == Decision::Fault,
                    gen_hal::power::Drain::default(),
                ));
            }
        }
        if let Some((action, failed, drain)) = &mut pending {
            match drain.poll(*action, now, platform::Active::prepare_power) {
                gen_hal::power::Preparation::Pending => {}
                gen_hal::power::Preparation::Failed => fault(display, true),
                gen_hal::power::Preparation::Ready => {
                    if *failed {
                        fault(display, true);
                    }
                    let action = *action;
                    let _ = writeln!(Console, "CHARGE_ONLY: prepared {action:?}");
                    let Err(error) = power::execute(action);
                    if action != Action::Shutdown || error != Failure::ExternalPower {
                        fault(display, true);
                    }
                    // Cable reattached between observation and final PMIC
                    // check. Stay headless; never return to the old UI/service.
                    platform::Active::cancel_power();
                    session = Session::new(timer::microseconds());
                    pending = None;
                }
            }
        }
        timer::schedule_presentation(pending.as_ref().map(|_| now.saturating_add(1000)));
        timer::schedule_device(platform::Active::next_maintenance_us());
        timer::wait();
    }
}
