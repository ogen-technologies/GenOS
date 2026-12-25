//! QEMU-only deadline owner exercised by the real main loop and renderer.
//! Three short exchanges; no MMIO, charger, watchdog or physical admission.
use core::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(3_000_000);
static LEFT: AtomicU64 = AtomicU64::new(0);
static LAST: AtomicU64 = AtomicU64::new(0);
static COMPLETE: AtomicU64 = AtomicU64::new(0);
static FRAMES: AtomicU64 = AtomicU64::new(0);
static INITIAL_FRAMES: AtomicU64 = AtomicU64::new(0);
static WORST_GAP: AtomicU64 = AtomicU64::new(0);
static GPU_PROGRESS: AtomicU64 = AtomicU64::new(0);
static GPU_SEEN: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn pending() -> bool {
    LEFT.load(Ordering::Relaxed) != 0
}
#[cfg(feature = "maintenance-failure-selftest")]
pub fn failed() -> bool {
    COMPLETE.load(Ordering::Relaxed) == 3
}
pub fn deadline() -> Option<u64> {
    let next = NEXT.load(Ordering::Relaxed);
    (next != 0).then_some(next)
}
pub fn frame() {
    assert!(
        !pending(),
        "composition stretched a pending device exchange"
    );
    FRAMES.fetch_add(1, Ordering::Relaxed);
}
pub fn progress() {
    let now = crate::arch::aarch64::timer::microseconds();
    let Some(next) = deadline() else { return };
    if now < next {
        return;
    }
    let left = LEFT.load(Ordering::Relaxed);
    if left == 0 {
        if COMPLETE.load(Ordering::Relaxed) == 0 {
            INITIAL_FRAMES.store(FRAMES.load(Ordering::Relaxed), Ordering::Relaxed);
        }
        LEFT.store(6, Ordering::Relaxed);
    } else {
        let gap = now - LAST.load(Ordering::Relaxed);
        WORST_GAP.fetch_max(gap, Ordering::Relaxed);
        assert!(
            gap < 20_000,
            "device exchange exceeded its absolute deadline"
        );
        LEFT.store(left - 1, Ordering::Relaxed);
        if left == 1 {
            let count = COMPLETE.fetch_add(1, Ordering::Relaxed) + 1;
            if count == 3 {
                let frames =
                    FRAMES.load(Ordering::Relaxed) - INITIAL_FRAMES.load(Ordering::Relaxed);
                assert!(
                    frames > 0,
                    "maintenance starved presentation between bursts"
                );
                if GPU_SEEN.load(Ordering::Relaxed) {
                    assert!(
                        GPU_PROGRESS.load(Ordering::Relaxed) > 0,
                        "maintenance starved the in-flight GPU presenter"
                    );
                }
                use core::fmt::Write;
                let _ = writeln!(
                    crate::console::Console,
                    "MAINTENANCE_RUNTIME_PASS: bursts={count} frames={frames} max_gap_us={} gpu_progress={}",
                    WORST_GAP.load(Ordering::Relaxed),
                    GPU_PROGRESS.load(Ordering::Relaxed)
                );
                NEXT.store(0, Ordering::Relaxed);
            } else {
                NEXT.store(now + 1_000_000, Ordering::Relaxed);
            }
            return;
        }
    }
    LAST.store(now, Ordering::Relaxed);
    NEXT.store(now + 1000, Ordering::Relaxed);
}

/// Test-only observation around the real renderer, without a second backend,
/// different packets, resources or scheduling policy.
pub struct Observed<D>(D);
impl<D> Observed<D> {
    pub fn new(inner: D) -> Self {
        GPU_SEEN.store(true, Ordering::Relaxed);
        Self(inner)
    }
    pub fn inner_mut(&mut self) -> &mut D {
        &mut self.0
    }
}
impl<D: gen_graphics::device::RenderDevice> gen_graphics::device::RenderDevice for Observed<D> {
    type Prepared = D::Prepared;
    fn stop(&mut self) -> Result<(), gen_graphics::GraphicsError> {
        self.0.stop()
    }
    fn begin_recovery(&mut self) -> gen_graphics::supervisor::Recovery {
        self.0.begin_recovery()
    }
    fn capabilities(&self) -> gen_graphics::GraphicsCapabilities {
        self.0.capabilities()
    }
    fn submission_cost(&self) -> gen_graphics::SubmissionCost {
        self.0.submission_cost()
    }
    fn writable_outputs(&self) -> u8 {
        self.0.writable_outputs()
    }
    fn upload(
        &mut self,
        image: gen_graphics::ImageUpload<'_>,
    ) -> Result<(), gen_graphics::GraphicsError> {
        assert!(
            !pending(),
            "asset upload stretched a pending device exchange"
        );
        self.0.upload(image)
    }
    fn prepare(
        &mut self,
        scene: &gen_graphics::SceneFrame<'_>,
        lease: gen_graphics::submission::FrameLease,
    ) -> Result<Self::Prepared, gen_graphics::GraphicsError> {
        frame();
        self.0.prepare(scene, lease)
    }
    fn invalidate(&mut self, epoch: u64) -> Result<(), gen_graphics::GraphicsError> {
        self.0.invalidate(epoch)
    }
}
impl<D: gen_graphics::device::Presenter> gen_graphics::device::Presenter for Observed<D> {
    fn present(&mut self, prepared: Self::Prepared) -> Result<(), gen_graphics::GraphicsError> {
        self.0.present(prepared)
    }
    fn poll_event(
        &mut self,
    ) -> Result<Option<gen_graphics::submission::FrameEvent>, gen_graphics::GraphicsError> {
        if pending() {
            GPU_PROGRESS.fetch_add(1, Ordering::Relaxed);
        }
        self.0.poll_event()
    }
    fn ready(&mut self) -> Result<bool, gen_graphics::GraphicsError> {
        self.0.ready()
    }
}
