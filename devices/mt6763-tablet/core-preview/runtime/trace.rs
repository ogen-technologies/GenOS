//! Structured boot evidence only. No user text, pixels, RNG bytes or keys.
use core::{
    arch::asm,
    sync::atomic::{AtomicBool, Ordering},
};
use ogen_t40_port::diagnostic::Log;
static mut LOG: Log = Log::new();
static BUSY: AtomicBool = AtomicBool::new(false);
static INITIALIZED: AtomicBool = AtomicBool::new(false);
#[derive(Clone, Copy)]
struct CommitStats {
    count: u64,
    bytes: u64,
    maximum_ticks: u64,
}
static mut COMMITS: CommitStats = CommitStats {
    count: 0,
    bytes: 0,
    maximum_ticks: 0,
};

pub fn init(session: &[u8; 32]) {
    // Set only after the caller has validated the inherited trace reservation.
    INITIALIZED.store(true, Ordering::Release);
    let mut nonce = [0u8; 16];
    for (index, byte) in nonce.iter_mut().enumerate() {
        *byte = unsafe { core::ptr::read_volatile(session.as_ptr().add(16 + index)) };
    }
    record(
        1,
        u64::from_le_bytes(nonce[..8].try_into().unwrap()),
        u64::from_le_bytes(nonce[8..].try_into().unwrap()),
    );
}
pub fn record(stage: u32, a: u64, b: u64) {
    if !INITIALIZED.load(Ordering::Acquire) {
        return;
    }
    let _interrupts = crate::scheduler::InterruptGuard::new();
    if BUSY.swap(true, Ordering::Acquire) {
        return;
    }
    let began = super::super::ticks();
    let update = unsafe {
        let pointer = &raw mut LOG;
        let log = &mut *pointer;
        log.record_update(stage, a, b)
    };
    const BASE: usize = 0x5449f000;
    unsafe {
        core::ptr::write_volatile(BASE as *mut u32, 0);
        asm!("dsb sy", options(nostack));
        for (index, &byte) in update.body().iter().enumerate() {
            core::ptr::write_volatile((BASE + update.offset() + index) as *mut u8, byte);
        }
        for (index, &byte) in update.header().iter().enumerate() {
            core::ptr::write_volatile((BASE + 4 + index) as *mut u8, byte);
        }
        asm!("dsb sy", options(nostack));
        core::ptr::write_volatile(BASE as *mut u32, gen_boot::trace::SIGNATURE);
        asm!("dsb sy", options(nostack));
    }
    // Same sole writer and IRQ exclusion as LOG. Only public work counters;
    // no service data, user content or retained memory is read for profiling.
    let elapsed = super::super::ticks().wrapping_sub(began);
    let stats_pointer = &raw mut COMMITS;
    unsafe {
        let stats = &mut *stats_pointer;
        stats.count = stats.count.saturating_add(1);
        stats.bytes = stats
            .bytes
            .saturating_add((update.body().len() + update.header().len() + 8) as u64);
        stats.maximum_ticks = stats.maximum_ticks.max(elapsed);
    }
    BUSY.store(false, Ordering::Release);
}

pub fn commit_stats() -> (u64, u64, u64) {
    let _guard = crate::scheduler::InterruptGuard::new();
    let pointer = &raw const COMMITS;
    let stats = unsafe { *pointer };
    (stats.count, stats.bytes, stats.maximum_ticks)
}

/// Immutable copy used only by the explicit diagnostic USB boot.
pub fn snapshot() -> ogen_t40_port::diagnostic::Console {
    let _guard = crate::scheduler::InterruptGuard::new();
    let pointer = &raw const LOG;
    unsafe { (&*pointer).encode() }
}
