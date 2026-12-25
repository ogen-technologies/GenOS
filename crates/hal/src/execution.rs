//! Cumulative execution time of a preempted context, in monotonic timer ticks.
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// The scheduler serializes reads and transitions (on CPU0 with IRQs masked).
/// Atomics permit static storage without exposing an unsafe mutable reference.
/// Suspended time never consumes an application's execution allowance.
pub struct Clock {
    total: AtomicU64,
    since: AtomicU64,
    running: AtomicBool,
}
impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}
impl Clock {
    pub const fn new() -> Self {
        Self {
            total: AtomicU64::new(0),
            since: AtomicU64::new(0),
            running: AtomicBool::new(false),
        }
    }
    pub fn resume(&self, now: u64) {
        if !self.running.load(Ordering::Relaxed) {
            self.since.store(now, Ordering::Relaxed);
            self.running.store(true, Ordering::Relaxed);
        }
    }
    pub fn suspend(&self, now: u64) {
        if self.running.load(Ordering::Relaxed) {
            self.total.store(self.ticks(now), Ordering::Relaxed);
            self.running.store(false, Ordering::Relaxed);
        }
    }
    pub fn ticks(&self, now: u64) -> u64 {
        let total = self.total.load(Ordering::Relaxed);
        if self.running.load(Ordering::Relaxed) {
            total.saturating_add(now.saturating_sub(self.since.load(Ordering::Relaxed)))
        } else {
            total
        }
    }
}
