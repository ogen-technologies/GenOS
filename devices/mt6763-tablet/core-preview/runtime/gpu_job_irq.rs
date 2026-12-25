//! JOB completion proof through the shared bounded GPU event owner.
use super::gpu_events::Owner;
use ogen_t40_port::gpu::{
    arena::Memory,
    dma::{self, Report},
    dma_image::Image,
    memory,
    polarity::Line,
    power::Counter,
};
pub const ENABLED: bool = match option_env!("OGEN_T40_GPU_JOB_IRQ") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_GPU_JOB_IRQ_PROBE_V1"
} else {
    b"OGEN_NATIVE_GPU_JOB_IRQ_DISABLED_V1"
};

static OWNER: Owner = Owner::new(Line::Job);
pub fn marker() {
    core::hint::black_box(MODE);
}
pub fn safe_to_close() -> bool {
    !ENABLED || OWNER.safe_to_close()
}
pub fn interrupt(id: u32) -> bool {
    ENABLED && OWNER.interrupt(id)
}
pub fn run(
    bus: &mut impl memory::Registers,
    clock: &mut impl Counter,
    image: &mut Image<'_, impl Memory>,
    hz: u64,
) -> (Report, Option<Report>) {
    if !ENABLED {
        return (Report::denied(), None);
    }
    OWNER
        .run(|witness| {
            let result = dma::run_with_completion(bus, clock, image, hz, witness);
            let verified = result.0.code() == 0x30f && result.1.is_some_and(|r| r.code() == 0x30f);
            (result, verified)
        })
        .unwrap_or((Report::denied(), None))
}
