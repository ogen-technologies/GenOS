//! Host-only instrumentation; never linked into the OS or its allocator.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counts {
    pub allocations: usize,
    pub reallocations: usize,
    pub requested_bytes: usize,
}
thread_local! {
    // A test runner's other threads and their output cannot affect this scope.
    static TRACKING: Cell<Option<Counts>> = const { Cell::new(None) };
}
pub struct CountingAllocator;
fn record(bytes: usize, reallocation: bool) {
    let _ = TRACKING.try_with(|tracking| {
        if let Some(mut counts) = tracking.get() {
            counts.allocations += usize::from(!reallocation);
            counts.reallocations += usize::from(reallocation);
            counts.requested_bytes = counts.requested_bytes.saturating_add(bytes);
            tracking.set(Some(counts));
        }
    });
}
// SAFETY: pointer ownership, layout and allocation operations are forwarded
// unchanged to System. Counters use allocation-free, const-initialized TLS.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record(layout.size(), false);
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record(layout.size(), false);
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        record(size, true);
        unsafe { System.realloc(ptr, layout, size) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}
pub fn measure<R>(f: impl FnOnce() -> R) -> (R, Counts) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TRACKING.with(|v| v.set(None));
        }
    }
    TRACKING.with(|v| {
        assert!(v.get().is_none(), "allocation measurements cannot nest");
        v.set(Some(Counts::default()));
    });
    let _reset = Reset;
    let result = f();
    let counts = TRACKING.with(|v| v.take().unwrap());
    (result, counts)
}
