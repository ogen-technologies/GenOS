//! Actual ARM64 stack switches and timer preemption, only in the EL0 test image.
use super::{Context, install_context, sleep_context, wake_context};
use crate::{console::Console, timer};
use core::{
    fmt::Write,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
static STOP: AtomicBool = AtomicBool::new(false);
static RESIDENT: AtomicU64 = AtomicU64::new(0);
static INTERACTIVE: AtomicU64 = AtomicU64::new(0);
static PARKED: AtomicU64 = AtomicU64::new(0);
extern "C" fn probe(argument: usize) -> ! {
    let (context, counter, bit) = if argument == 1 {
        (Context::Resident, &RESIDENT, 1)
    } else {
        (Context::Interactive, &INTERACTIVE, 2)
    };
    let mut canary = [0xdecafbad12345678u64; 16];
    loop {
        assert_eq!(super::current_context(), context);
        assert!(canary.iter().all(|v| *v == 0xdecafbad12345678));
        core::hint::black_box(&mut canary);
        if STOP.load(Ordering::Acquire) {
            PARKED.fetch_or(bit, Ordering::AcqRel);
            sleep_context(context, None, || true);
        } else {
            counter.fetch_add(1, Ordering::Relaxed);
            let until = timer::microseconds().saturating_add(100);
            while timer::microseconds() < until {
                core::hint::spin_loop();
            }
            sleep_context(context, Some(500), || true);
        }
    }
}

pub fn run() {
    assert!(super::service_context());
    // SAFETY: dedicated test owners with no I/O/heap and separately guarded stacks.
    unsafe {
        install_context(Context::Resident, probe, 1).unwrap();
        install_context(Context::Interactive, probe, 2).unwrap();
    }
    assert!(wake_context(Context::Resident));
    assert!(wake_context(Context::Interactive));
    let start = timer::microseconds();
    let until = start.saturating_add(60_000);
    let execution = super::execution_ticks();
    while timer::microseconds() < until {
        core::hint::spin_loop();
    }
    let cpu = super::execution_ticks().saturating_sub(execution);
    assert!(RESIDENT.load(Ordering::Relaxed) >= 3);
    assert!(INTERACTIVE.load(Ordering::Relaxed) >= 3);
    assert!(timer::ticks_to_microseconds(cpu) < timer::microseconds() - start);
    STOP.store(true, Ordering::Release);
    wake_context(Context::Resident);
    wake_context(Context::Interactive);
    let stop_deadline = timer::microseconds().saturating_add(100_000);
    while PARKED.load(Ordering::Acquire) != 3
        || !super::with_dispatch(|d| {
            d.quiescent(Context::Resident) && d.quiescent(Context::Interactive)
        })
        .unwrap_or(false)
    {
        assert!(timer::microseconds() < stop_deadline, "owner did not park");
        super::sleep_service(Some(100), || true);
    }
    let _ = writeln!(Console, "SCHEDULER_TEST four-context-preemption: PASS");
}
