//! Single-CPU privileged allocator. Interrupts are masked only while manipulating
//! allocator metadata; cryptographic work is never performed under this guard.
use core::{
    alloc::{GlobalAlloc, Layout},
    cell::UnsafeCell,
    ptr::NonNull,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};
use linked_list_allocator::Heap;
struct Allocator {
    system: UnsafeCell<Heap>,
    presentation: UnsafeCell<Heap>,
    system_start: AtomicUsize,
    system_end: AtomicUsize,
    presentation_start: AtomicUsize,
    presentation_end: AtomicUsize,
}
// SAFETY: CPU0 only, all accesses exclude interrupts, no allocation in NMI/SError.
unsafe impl Sync for Allocator {}
#[global_allocator]
static ALLOCATOR: Allocator = Allocator {
    system: UnsafeCell::new(Heap::empty()),
    presentation: UnsafeCell::new(Heap::empty()),
    system_start: AtomicUsize::new(0),
    system_end: AtomicUsize::new(0),
    presentation_start: AtomicUsize::new(0),
    presentation_end: AtomicUsize::new(0),
};
// Only consulted before the scheduler starts. Once actors can preempt one
// another, their scheduler identity selects the arena, never a shared scope.
static BOOT_PRESENTATION: AtomicBool = AtomicBool::new(false);

pub struct PresentationScope(bool);
impl Drop for PresentationScope {
    fn drop(&mut self) {
        BOOT_PRESENTATION.store(self.0, Ordering::Relaxed);
    }
}
pub fn presentation_scope() -> PresentationScope {
    PresentationScope(BOOT_PRESENTATION.swap(true, Ordering::Relaxed))
}
impl Allocator {
    fn presentation_owner(&self) -> bool {
        self.presentation_start.load(Ordering::Acquire) != 0
            && if crate::scheduler::enabled() {
                crate::scheduler::current_context() == crate::scheduler::Context::Ui
            } else {
                BOOT_PRESENTATION.load(Ordering::Relaxed)
            }
    }
}
struct InterruptMask(u64);
impl InterruptMask {
    fn new() -> Self {
        let old = crate::arch::disable_interrupts();
        Self(old)
    }
}
impl Drop for InterruptMask {
    fn drop(&mut self) {
        crate::arch::restore_interrupts(self.0);
    }
}
// SAFETY: the memory range is private and fixed. GlobalAlloc callers obey Layout
// ownership; metadata is accessed under the interrupt mask on the sole CPU.
unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _guard = InterruptMask::new();
        unsafe {
            let heap = if self.presentation_owner() {
                self.presentation.get()
            } else {
                self.system.get()
            };
            // Exhaustion stays local to this owner. No silent spill from UI
            // into the cryptographic/service heap can evade its admission.
            (&mut *heap)
                .allocate_first_fit(layout)
                .map_or(core::ptr::null_mut(), NonNull::as_ptr)
        }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let _guard = InterruptMask::new();
        if let Some(ptr) = NonNull::new(ptr) {
            let address = ptr.as_ptr() as usize;
            let is_presentation = address >= self.presentation_start.load(Ordering::Acquire)
                && address < self.presentation_end.load(Ordering::Relaxed);
            let heap = if is_presentation {
                self.presentation.get()
            } else {
                assert!(
                    address >= self.system_start.load(Ordering::Acquire)
                        && address < self.system_end.load(Ordering::Relaxed),
                    "foreign heap allocation"
                );
                self.system.get()
            };
            unsafe {
                (&mut *heap).deallocate(ptr, layout);
            }
        }
    }
}
/// # Safety
/// Once on CPU0 after MMU maps the validated, exclusive heap reservation.
pub unsafe fn init(region: gen_hal::Region) {
    let _guard = InterruptMask::new();
    let end = region
        .start
        .checked_add(region.size)
        .expect("heap region overflow");
    assert!(region.start != 0 && region.size >= 4096);
    assert_eq!(
        ALLOCATOR.system_start.load(Ordering::Relaxed),
        0,
        "heap initialized twice"
    );
    unsafe {
        (&mut *ALLOCATOR.system.get()).init(region.start as *mut u8, region.size);
    }
    ALLOCATOR.system_end.store(end, Ordering::Relaxed);
    ALLOCATOR
        .system_start
        .store(region.start, Ordering::Release);
}

/// # Safety
/// Once, before Interface construction on CPU0. The BSP maps and exclusively
/// reserves this RAM; it must not alias pixels, DMA, user memory or the heap.
pub unsafe fn init_presentation(region: gen_hal::Region) {
    let _guard = InterruptMask::new();
    let end = region
        .start
        .checked_add(region.size)
        .expect("UI heap region overflow");
    assert!(region.start != 0 && region.size == 8 * 1024 * 1024);
    assert_eq!(
        ALLOCATOR.presentation_start.load(Ordering::Relaxed),
        0,
        "UI heap initialized twice"
    );
    assert!(
        end <= ALLOCATOR.system_start.load(Ordering::Acquire)
            || region.start >= ALLOCATOR.system_end.load(Ordering::Relaxed),
        "UI/service heap overlap"
    );
    // SAFETY: caller transfers the exclusive BSP reservation under IRQ mask.
    unsafe {
        (&mut *ALLOCATOR.presentation.get()).init(region.start as *mut u8, region.size);
    }
    ALLOCATOR.presentation_end.store(end, Ordering::Relaxed);
    ALLOCATOR
        .presentation_start
        .store(region.start, Ordering::Release);
}

pub fn presentation_usage() -> Option<(usize, usize)> {
    let _guard = InterruptMask::new();
    (ALLOCATOR.presentation_start.load(Ordering::Acquire) != 0).then(|| {
        // SAFETY: IRQ mask excludes allocator metadata updates on CPU0.
        let heap = unsafe { &*ALLOCATOR.presentation.get() };
        (heap.used(), heap.free())
    })
}
