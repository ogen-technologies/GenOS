//! One resident charger owner on the main context. IRQs never access it.
//! The status projection is separate so a preempting service cannot borrow a
//! partially progressed driver. No frame, display or private data dependency.
use super::charge_service::Runtime;
use gen_hal::power::Preparation;
use ogen_t40_port::eta6963::{Scope, Sensors, service::State};

pub const ENABLED: bool = super::native_scene::SYSTEM || super::native_scene::TRIAL;
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_RESIDENT_CHARGE_SERVICE_V1"
} else {
    b"OGEN_NATIVE_RESIDENT_CHARGE_SERVICE_DISABLED_V1"
};
static mut OWNER: Option<Runtime> = None;
static mut RESUME: bool = false;
static mut FAILED: bool = false;
static mut PROJECTION: Option<Sensors> = None;
// Public lifetime totals across healthy power cancellation, no sensor content.
static mut RETIRED_COUNTS: [u32; 2] = [0; 2];

/// Sole boot CPU, before GIC/timer initialization and before other bus owners.
pub fn capture() -> Result<(), &'static str> {
    core::hint::black_box(MODE);
    if !ENABLED {
        return Ok(());
    }
    let slot = &raw mut OWNER;
    // SAFETY: mapped_boot calls this exactly once, with IRQs masked.
    if unsafe { (*slot).is_some() } {
        return Err("charger already owned");
    }
    let owner = Runtime::capture_scoped(super::super::ticks(), Scope::Resident)
        .map_err(|_| "resident charger cold handoff")?;
    unsafe {
        *slot = Some(owner);
    }
    Ok(())
}

/// At most one deferred exchange per main-loop turn, with IRQs enabled.
pub(super) fn progress() {
    if !ENABLED {
        return;
    }
    let now = super::super::ticks();
    let mut escape = false;
    // SAFETY: only main-context progress/prepare/cancel/deadline use OWNER.
    // IRQ handlers and the preempting service use only PROJECTION below.
    unsafe {
        if FAILED {
            return;
        }
        let slot = &raw mut OWNER;
        let Some(owner) = (&mut *slot).as_mut() else {
            return;
        };
        if RESUME && owner.policy.state() == State::Complete {
            let counts = [owner.policy.samples(), owner.policy.feeds()];
            if owner.resume(now) {
                RETIRED_COUNTS[0] = RETIRED_COUNTS[0].saturating_add(counts[0]);
                RETIRED_COUNTS[1] = RETIRED_COUNTS[1].saturating_add(counts[1]);
            }
            RESUME = false;
        }
        if let Err(error) = owner.poll(now) {
            FAILED = true;
            escape = owner.may_charge();
            super::trace::record(0x480, error as u64 + 1, u64::from(escape));
        }
        let _guard = crate::scheduler::InterruptGuard::new();
        PROJECTION = if FAILED { None } else { owner.policy.latest() };
    }
    if escape {
        // An uncertain active-charge transfer is never retried. Exit to the
        // independent firmware route before the charger's 40s watchdog can
        // restore its higher default charge-current limit.
        super::boot_mode::prepare_fault_return();
        super::reset_to_fastboot();
    }
    super::runtime_trial::observe(sample(now));
}
pub fn next_deadline_us() -> Option<u64> {
    if !ENABLED {
        return None;
    }
    // SAFETY: main-context read, not an IRQ callback.
    unsafe {
        if FAILED {
            return None;
        }
        if RESUME {
            return Some(crate::arch::aarch64::timer::microseconds());
        }
        let slot = &raw const OWNER;
        (&*slot)
            .as_ref()
            .and_then(Runtime::next_deadline)
            .map(crate::arch::aarch64::timer::ticks_to_microseconds)
    }
}
/// Main-only query; the existing sampler/charger absolute deadlines bound
/// this burst. No frame may stretch an outstanding WACS/I2C transaction.
pub fn in_flight() -> bool {
    let slot = &raw const OWNER;
    ENABLED && unsafe { !FAILED && (RESUME || (&*slot).as_ref().is_some_and(Runtime::in_flight)) }
}
/// A terminal failure is distinct from an idle exchange or a thermal pause.
/// Main context only, with the same sole owner as progress/prepare.
pub fn failed() -> bool {
    let slot = &raw const OWNER;
    ENABLED
        && unsafe {
            FAILED
                || (&*slot)
                    .as_ref()
                    .is_some_and(|owner| owner.policy.terminal_failure())
        }
}
pub fn prepare() -> Preparation {
    if !ENABLED {
        return Preparation::Ready;
    }
    // SAFETY: only the main power handoff calls this; no I/O here.
    unsafe {
        if FAILED {
            return Preparation::Failed;
        }
        let slot = &raw mut OWNER;
        let Some(owner) = (&mut *slot).as_mut() else {
            return Preparation::Failed;
        };
        RESUME = false;
        owner.policy.stop();
        match owner.policy.state() {
            State::Complete if !owner.may_charge() => Preparation::Ready,
            State::Failed => Preparation::Failed,
            _ => Preparation::Pending,
        }
    }
}
pub fn cancel() {
    if ENABLED {
        // SAFETY: main-context request only; progress performs any resumption.
        unsafe {
            RESUME = true;
        }
    }
}

/// Numeric evidence after the live service has stopped. The explicit runtime
/// trial is the only caller; this does not grant any new register capability.
pub(super) fn close_trial() -> bool {
    if !super::runtime_trial::enabled() {
        return false;
    }
    let _guard = crate::scheduler::InterruptGuard::new();
    let slot = &raw mut OWNER;
    // SAFETY: main-context final handoff, no later service progress is allowed.
    let Some(owner) = (unsafe { &mut *slot }).as_mut() else {
        return false;
    };
    let pack = |bytes: &[u8]| {
        bytes
            .iter()
            .enumerate()
            .fold(0u64, |v, (i, b)| v | u64::from(*b) << (8 * i))
    };
    let initial = owner.policy.initial_image();
    let final_image = owner.policy.latest_image();
    let closed = owner.policy.state() == State::Complete && !owner.may_charge();
    let restored = closed && owner.restore().is_ok();
    super::trace::record(
        0x4c0,
        u64::from(
            owner
                .policy
                .samples()
                .saturating_add(unsafe { RETIRED_COUNTS[0] }),
        ),
        u64::from(
            owner
                .policy
                .feeds()
                .saturating_add(unsafe { RETIRED_COUNTS[1] }),
        ),
    );
    super::trace::record(
        0x4c1,
        pack(&initial.registers[..8]),
        pack(&initial.registers[8..]),
    );
    super::trace::record(
        0x4c2,
        pack(&final_image.registers[..8]),
        pack(&final_image.registers[8..]),
    );
    super::trace::record(
        0x4c3,
        u64::from(closed) | u64::from(restored) << 1,
        owner.policy.reason().map_or(0, |e| e as u64 + 1),
    );
    // Unsafe active charging must reach the independent firmware immediately,
    // rather than wait for USB evidence with a live watchdog.
    if owner.may_charge() {
        super::boot_mode::prepare_fault_return();
        super::reset_to_fastboot();
    }
    restored && owner.policy.reason().is_none()
}
pub(in super::super) fn sample(now: u64) -> Option<Sensors> {
    let _guard = crate::scheduler::InterruptGuard::new();
    // SAFETY: copying this separate projection under a short IRQ guard is
    // valid in either scheduler context and never touches the live driver.
    unsafe { PROJECTION }.filter(|s| now.wrapping_sub(s.observed_at) <= super::super::HZ * 2)
}

const _: () =
    assert!(core::mem::size_of::<Runtime>() + core::mem::size_of::<Option<Sensors>>() + 16 <= 900);
