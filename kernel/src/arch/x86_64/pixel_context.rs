//! CPU0's preemptible, supervisor-only SSE2 pixel bank. Interrupt handling
//! always begins with vectors disabled. Only the exact saved kernel return
//! frame can resume an interrupted drawing operation.
use crate::scheduler::InterruptGuard;
use core::{
    arch::asm,
    sync::atomic::{AtomicUsize, Ordering},
};

const IDLE: usize = 0;
const DRAWING: usize = 1;
// Otherwise contains the private address of the interrupted supervisor frame.
static OWNER: AtomicUsize = AtomicUsize::new(IDLE);
static ORIGINAL_CR0: AtomicUsize = AtomicUsize::new(0);
#[repr(C, align(16))]
struct Bank([u128; 16]);
static mut SAVED: Bank = Bank([0; 16]);

unsafe extern "C" {
    fn ogen_x86_save_pixels(bank: *mut Bank);
    fn ogen_x86_restore_pixels(bank: *mut Bank);
    fn ogen_x86_clear_pixels();
}

unsafe fn access(cr0: usize) {
    unsafe {
        asm!("mov cr0, {}", in(reg) cr0, options(nostack, preserves_flags));
    }
}

pub(super) fn acquire() -> bool {
    let _irq = InterruptGuard::new();
    if OWNER.load(Ordering::Acquire) != IDLE
        || crate::scheduler::current_context() != gen_hal::dispatch::Context::Ui
    {
        return false;
    }
    let cr0: usize;
    unsafe {
        asm!("mov {}, cr0", out(reg) cr0, options(nomem, nostack, preserves_flags));
    }
    if cr0 & 12 != 12 {
        return false;
    }
    ORIGINAL_CR0.store(cr0, Ordering::Relaxed);
    unsafe {
        access(cr0 & !12);
    }
    OWNER.store(DRAWING, Ordering::Release);
    true
}

pub(super) fn release() {
    let _irq = InterruptGuard::new();
    debug_assert_eq!(OWNER.load(Ordering::Acquire), DRAWING);
    unsafe {
        ogen_x86_clear_pixels();
        access(ORIGINAL_CR0.load(Ordering::Relaxed));
    }
    OWNER.store(IDLE, Ordering::Release);
}

#[cfg(feature = "device-deadline-selftest")]
static PREEMPTIONS: AtomicUsize = AtomicUsize::new(0);

/// Called by the interrupt gate on CPU0, before dispatch, with IRQs masked.
pub(super) fn interrupt(frame: &crate::task::Frame) {
    if OWNER.load(Ordering::Acquire) == DRAWING {
        assert!(!super::user_status(frame.status));
        unsafe {
            ogen_x86_save_pixels(&raw mut SAVED);
            access(ORIGINAL_CR0.load(Ordering::Relaxed));
        }
        OWNER.store(core::ptr::from_ref(frame).addr(), Ordering::Release);
        #[cfg(feature = "device-deadline-selftest")]
        PREEMPTIONS.fetch_add(1, Ordering::Relaxed);
    }
}

/// Zero is the scheduler's exit sentinel. Other contexts keep their ordinary
/// vector policy, including the independent inference capsule restore gate.
pub(super) fn resume(frame: usize) {
    if frame > DRAWING && OWNER.load(Ordering::Acquire) == frame {
        unsafe {
            access(ORIGINAL_CR0.load(Ordering::Relaxed) & !12);
            ogen_x86_restore_pixels(&raw mut SAVED);
        }
        OWNER.store(DRAWING, Ordering::Release);
    }
}

/// Exercise the real APIC interrupt entry/return between two integer pixel
/// operations. This is present only in the disposable deadline test image.
#[cfg(feature = "device-deadline-selftest")]
pub(super) fn check_interrupt() {
    use core::fmt::Write;
    let expected = core::array::from_fn(|i| (i as u128 + 1) * (u128::MAX / 17));
    let mut seed = Bank(expected);
    let mut result = Bank([0; 16]);
    assert!(acquire());
    assert!(!acquire());
    unsafe {
        ogen_x86_restore_pixels(&mut seed);
    }
    let previous = PREEMPTIONS.load(Ordering::Relaxed);
    let start = super::timer::microseconds();
    super::timer::schedule_frame(Some(start + 2_000));
    while PREEMPTIONS.load(Ordering::Relaxed) == previous {
        super::timer::wait();
        assert!(super::timer::microseconds().saturating_sub(start) < 2_000_000);
    }
    unsafe {
        ogen_x86_save_pixels(&mut result);
    }
    release();
    assert_eq!(seed.0, [0; 16]);
    assert_eq!(result.0, expected);
    let cr0: usize;
    unsafe {
        asm!("mov {}, cr0", out(reg) cr0, options(nomem, nostack, preserves_flags));
    }
    assert_eq!(cr0 & 12, 12);
    let _ = writeln!(
        crate::console::Console,
        "PIXEL_BANK: x86 APIC preemption / restored and retired / PASS"
    );
}
