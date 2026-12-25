//! Bounded qualification of the deferred service with timer sleeps and a dark
//! phase. The runtime owner is also the integration point for the full OS.
use super::charge_service::Runtime;
use crate::arch::aarch64::{mmio, timer};
use ogen_t40_port::{
    eta6963::{Error, service::State},
    thermal,
};
pub const ENABLED: bool = super::usb_diag::CHARGE_TRIAL;
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_CHARGE_CONTROL_TRIAL_V2"
} else {
    b"OGEN_NATIVE_CHARGE_CONTROL_TRIAL_DISABLED_V1"
};
const HZ: u64 = 13_000_000;
fn now() -> u64 {
    super::super::ticks()
}
fn trace(tag: u32, a: u64, b: u64) {
    super::trace::record(tag, a, b);
}
fn packed(raw: &[u8]) -> u64 {
    raw.iter()
        .enumerate()
        .fold(0, |v, (i, &b)| v | u64::from(b) << (8 * i))
}
fn mmio_read(address: usize) -> u32 {
    unsafe { mmio::read32(address) }
}
pub fn run(display: &mut super::display::Display) {
    core::hint::black_box(MODE);
    if !ENABLED {
        return;
    }
    let start = now();
    let mut flags = 0u64;
    let mut count = 0u64;
    let mut stage = 1;
    let mut polls = 0u64;
    let mut waits = 0u64;
    let mut busy = 0u64;
    let mut dark_at = 0u64;
    let mut light_at = 0u64;
    let clocks = mmio_read(0x100010ac);
    let pins = mmio_read(0x100053a0);
    let pwm = (mmio_read(0x1100e000), mmio_read(0x1100e01c));
    let daif: u64;
    unsafe {
        core::arch::asm!("mrs {}, daif",out(reg)daif,options(nomem,nostack));
    }
    trace(0x400, 2, 13);
    let result = (|| {
        if clocks == u32::MAX
            || clocks & 0x600000 != 0
            || pins >> 4 & 7 != 1
            || pins >> 16 & 7 != 1
            || pwm.0 & 1 != 1
        {
            return Err(Error::InitialState);
        }
        let mut runtime = Runtime::capture(now())?;
        timer::init().map_err(|_| Error::InitialState)?;
        let mut initial = false;
        let work = (|| {
            // This bounded laboratory harness sleeps using exactly the common
            // device-deadline timer; no spin-until-register-ready loop.
            for _ in 0..50_000 {
                let at = now();
                if at.wrapping_sub(start) >= 15 * HZ {
                    runtime.policy.stop();
                }
                if at.wrapping_sub(start) >= 17 * HZ {
                    return Err(Error::Deadline);
                }
                stage = 0x10 + runtime.policy.state() as u64;
                runtime.poll(at)?;
                if !initial && runtime.policy.initial_image().registers[11] == 0x3c {
                    let image = runtime.policy.initial_image();
                    trace(
                        0x401,
                        packed(&image.registers[..8]),
                        packed(&image.registers[8..]) | u64::from(image.latched_fault) << 32,
                    );
                    initial = true;
                }
                if runtime.policy.active() {
                    flags |= 2;
                }
                if runtime.policy.feeds() > 0 {
                    flags |= 4;
                }
                let samples = u64::from(runtime.policy.samples());
                if samples > count {
                    let sample = runtime.policy.latest().ok_or(Error::Protocol)?;
                    let (raw, control) = runtime.raw().ok_or(Error::Protocol)?;
                    let image = runtime.policy.latest_image();
                    let temp = thermal::estimate(
                        sample.thermistor_mv,
                        sample.thermistor_supply_mv,
                        sample.current_ua,
                    )
                    .map_err(|_| Error::Temperature)?;
                    let tag = 0x420 + count as u32 * 4;
                    trace(
                        tag,
                        u64::from(raw[0])
                            | u64::from(raw[1]) << 16
                            | u64::from(raw[2]) << 32
                            | u64::from(raw[3]) << 48,
                        sample.observed_at.wrapping_sub(start),
                    );
                    trace(
                        tag + 1,
                        sample.current_ua as i64 as u64,
                        temp.celsius as i64 as u64,
                    );
                    trace(
                        tag + 2,
                        packed(&image.registers[..8]),
                        packed(&image.registers[8..]) | u64::from(image.latched_fault) << 32,
                    );
                    trace(tag + 3, u64::from(control.0), u64::from(control.1));
                    count = samples;
                    flags |= 1;
                    if count == 7 {
                        display
                            .lab_charge_power(false)
                            .map_err(|_| Error::Transport)?;
                        dark_at = now().wrapping_sub(start);
                    }
                    if count >= 13 {
                        runtime.policy.stop();
                    }
                }
                busy = busy.saturating_add(now().wrapping_sub(at));
                if runtime.policy.state() == State::Complete {
                    stage = 5;
                    let image = runtime.policy.latest_image();
                    trace(
                        0x402,
                        packed(&image.registers[..8]),
                        packed(&image.registers[8..]),
                    );
                    flags |= 24;
                    return runtime.policy.reason().map_or(Ok(()), Err);
                }
                if let Some(deadline) = runtime.next_deadline() {
                    timer::schedule_device(Some(timer::ticks_to_microseconds(deadline)));
                    waits += 1;
                    timer::wait();
                    super::feed();
                } else {
                    return Err(Error::Protocol);
                }
            }
            Err(Error::Deadline)
        })();
        // An error is never hidden by a restoration. If a healthy I2C path is
        // still owned, drive the same sticky stop for at most one extra second.
        if work.is_err() && runtime.policy.state() != State::Failed {
            runtime.policy.stop();
            let stop = now();
            for _ in 0..4096 {
                if now().wrapping_sub(stop) >= HZ || runtime.policy.state() == State::Complete {
                    break;
                }
                if runtime.poll(now()).is_err() {
                    break;
                }
                if let Some(deadline) = runtime.next_deadline() {
                    timer::schedule_device(Some(timer::ticks_to_microseconds(deadline)));
                    timer::wait();
                    super::feed();
                }
            }
        }
        polls = runtime.polls();
        timer::schedule_device(None);
        // Cold controller preimages include the firmware IRQ mask. Do not
        // reinstate them with IRQs enabled; the diagnostic never resumes apps.
        unsafe {
            core::arch::asm!("msr daif, {}","msr cntp_ctl_el0, xzr","isb",in(reg)daif,options(nostack));
        }
        if runtime.policy.state() == State::Complete {
            runtime.restore()?;
            flags |= 32;
        }
        work
    })();
    if clocks == mmio_read(0x100010ac) && pins == mmio_read(0x100053a0) {
        flags |= 64;
    }
    if dark_at != 0 && display.lab_charge_power(true).is_ok() {
        light_at = now().wrapping_sub(start);
    }
    let final_pwm = (mmio_read(0x1100e000), mmio_read(0x1100e01c));
    trace(0x403, flags, count);
    trace(0x404, stage, result.err().map_or(0, |e| 1 + e as u64));
    trace(0x405, now().wrapping_sub(start), 0);
    trace(0x406, 0, 0);
    trace(0x407, polls, waits);
    trace(0x408, dark_at, light_at);
    trace(0x409, busy, u64::from(pwm == final_pwm));
}
