//! Public boot-only GPU output in the inherited spare. No service, UI, private
//! frame or permanent driver is enabled by this diagnostic.
use core::sync::atomic::{AtomicBool, Ordering};
use gen_boot::Region;
use ogen_t40_port::{
    gpu::{
        arena::Memory,
        dma::Report,
        dma_image,
        memory::{Error, Registers},
        power::Counter,
        scanout,
        scanout_image::{self, Arena, Image},
    },
    scanout::update::Topology,
};

pub const ENABLED: bool = match option_env!("OGEN_T40_GPU_SCANOUT") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_GPU_SCANOUT_PUBLIC_V1"
} else {
    b"OGEN_NATIVE_GPU_SCANOUT_DISABLED_V1"
};
const _: () = assert!(
    !ENABLED
        || (super::display_update::ENABLED
            && super::gpu_dma::CLEAR_ENABLED
            && !super::gpu_shader::ENABLED
            && !super::gpu_job_irq::ENABLED
            && !super::gpu_fault::ENABLED)
);
static mut CLAIM: Option<Arena> = None;
static READY: AtomicBool = AtomicBool::new(false);
static CPU_SAFE: AtomicBool = AtomicBool::new(true);
pub fn marker() {
    core::hint::black_box(MODE);
}
pub fn ready() -> bool {
    ENABLED && READY.load(Ordering::Acquire)
}
pub fn status_safe() -> bool {
    !ENABLED || CPU_SAFE.load(Ordering::Acquire)
}
pub fn reserve(
    owner: Region,
    occupied: impl IntoIterator<Item = Region>,
    framebuffer: Region,
) -> Result<(), &'static str> {
    if ENABLED {
        let claim = Arena::claim(owner, occupied, framebuffer)
            .map_err(|_| "GPU scanout tables/framebuffer ownership")?;
        unsafe {
            CLAIM = Some(claim);
        }
    }
    Ok(())
}
pub fn run(
    bus: &mut impl Registers,
    clock: &mut impl Counter,
    image: &mut dma_image::Image<'_, impl Memory>,
    hz: u64,
) -> (Report, Option<Report>) {
    let mut reports = scanout::ReportSet {
        memory: Report::denied(),
        clear: None,
        scanout: None,
    };
    let mut checked = false;
    let prepared = (|| {
        let claim = {
            let _guard = crate::scheduler::InterruptGuard::new();
            unsafe { core::ptr::replace(&raw mut CLAIM, None) }
        }
        .ok_or(Error::Precondition)?;
        let ovl = super::scanout_observation::capture().ok_or(Error::Precondition)?;
        let path = super::display_path::capture().ok_or(Error::Precondition)?;
        let topology = Topology::validate(&ovl, &path).map_err(|_| Error::Precondition)?;
        let mut tables =
            super::gpu_memory::Ram::<{ scanout_image::BASE }, { scanout_image::WORDS }>;
        let mut pixels =
            super::gpu_memory::Ram::<{ scanout_image::PIXEL_BASE }, { scanout_image::PIXEL_WORDS }>;
        let mut output =
            Image::prepare(claim, topology, &mut tables, &mut pixels).map_err(|_| Error::Memory)?;
        CPU_SAFE.store(false, Ordering::Release);
        reports = scanout::run(bus, clock, image, &mut output, hz);
        checked = reports.scanout.is_some_and(|r| r.code() == 0x30f);
        let safe = reports.memory.safe_to_close()
            && reports.clear.is_none_or(Report::safe_to_close)
            && reports.scanout.is_none_or(Report::safe_to_close);
        CPU_SAFE.store(safe, Ordering::Release);
        Ok::<(), Error>(())
    })();
    let mut report = reports.scanout.unwrap_or_else(Report::denied);
    if let Err(e) = prepared {
        report.error = Some(e);
    }
    super::gpu_dma::record(0x350, 1, report);
    super::trace::record(
        0x359,
        scanout_image::PIXEL_BASE,
        scanout_image::PIXEL_BYTES as u64,
    );
    super::trace::record(0x35a, scanout_image::PIXEL_VA, scanout_image::BASE);
    super::trace::record(
        0x35b,
        if checked {
            (scanout_image::PIXEL_BYTES / 4) as u64
        } else {
            0
        },
        ((scanout_image::BYTES as u64) << 32) | if checked { 7 } else { 0 },
    );
    READY.store(checked, Ordering::Release);
    if checked && super::display_stream::ENABLED {
        // The baseline output borrow has ended. No table is rewritten while
        // its AS is live. The larger persistent claim now owns this same gap.
        super::display_stream::run(bus, clock, image, hz);
    }
    (reports.memory, reports.clear)
}
