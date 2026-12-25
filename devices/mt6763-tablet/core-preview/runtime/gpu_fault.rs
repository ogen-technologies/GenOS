//! Closed MMU negative cases; the live compositor and private vault are absent.
use super::gpu_events::Owner;
use core::sync::atomic::{AtomicBool, Ordering};
use ogen_t40_port::gpu::{
    arena::Memory,
    dma::Report as DmaReport,
    dma_image::Image,
    fault::{self, Report},
    memory,
    polarity::Line,
    power::Counter,
};
pub const ENABLED: bool = match option_env!("OGEN_T40_GPU_FAULT") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_GPU_MMU_FAULT_PROBE_V1"
} else {
    b"OGEN_NATIVE_GPU_MMU_FAULT_DISABLED_V1"
};
static OWNER: Owner = Owner::new(Line::Mmu);
static CLOSED: AtomicBool = AtomicBool::new(false);
pub fn marker() {
    core::hint::black_box(MODE);
}
pub fn safe_to_close() -> bool {
    !ENABLED || (OWNER.safe_to_close() && CLOSED.load(Ordering::Acquire))
}
pub fn interrupt(id: u32) -> bool {
    ENABLED && OWNER.interrupt(id)
}
pub fn run(
    bus: &mut impl memory::Registers,
    clock: &mut impl Counter,
    image: &mut Image<'_, impl Memory>,
    hz: u64,
) -> DmaReport {
    if !ENABLED {
        return DmaReport::denied();
    }
    if let Some(batch) = OWNER.run(|witness| {
        let batch = fault::run(bus, clock, image, hz, witness);
        let verified = batch.verified();
        (batch, verified)
    }) {
        for (index, report) in batch.faults.into_iter().enumerate() {
            record(
                0x2b0 + index as u32 * 8,
                report.unwrap_or_else(Report::denied),
            );
        }
        super::gpu_dma::record(0x2c0, 2, batch.after.unwrap_or_else(DmaReport::denied));
        CLOSED.store(batch.safe_to_close(), Ordering::Release);
        batch.before
    } else {
        DmaReport::denied()
    }
}
fn record(base: u32, report: Report) {
    let r = report.lifecycle;
    super::trace::record(base, u64::from(report.code()), 1);
    super::trace::record(
        base + 1,
        u64::from(r.last_register),
        u64::from(r.last_value),
    );
    super::trace::record(
        base + 2,
        (u64::from(r.mmu_fault) << 32) | u64::from(r.job_status),
        r.fault_address,
    );
    super::trace::record(base + 3, report.header[0], report.header[1]);
    super::trace::record(base + 4, r.phase as u64, u64::from(r.submitted));
    if let Some(m) = r.mismatch {
        super::trace::record(base + 5, u64::from(m.byte_offset), m.expected);
        super::trace::record(base + 6, m.observed, 1);
    } else {
        super::trace::record(base + 5, u64::MAX, 0);
        super::trace::record(base + 6, 0, 0);
    }
}
