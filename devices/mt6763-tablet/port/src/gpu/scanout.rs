//! Diagnostic orchestration reusing the qualified DMA owner. Public pixels
//! only; presentation remains a separate OVL transaction after retirement.
use super::{
    arena::Memory,
    dma::{self, Report},
    dma_image,
    memory::Error,
    power::Counter,
    scanout_image,
};

pub struct ReportSet {
    pub memory: Report,
    pub clear: Option<Report>,
    pub scanout: Option<Report>,
}
pub fn run(
    bus: &mut impl super::memory::Registers,
    clock: &mut impl Counter,
    image: &mut dma_image::Image<'_, impl Memory>,
    output: &mut scanout_image::Image<'_, impl Memory, impl Memory>,
    hz: u64,
) -> ReportSet {
    let (memory, clear) = dma::run_with_clear(bus, clock, image, hz);
    let mut result = ReportSet {
        memory,
        clear,
        scanout: None,
    };
    if memory.code() != 0x30f || clear.is_none_or(|r| r.code() != 0x30f) {
        return result;
    }
    let mut report = Report::denied();
    if !matches!(output.inspect(false), Ok(None)) || image.prepare_scanout().is_err() {
        report.error = Some(Error::Memory);
    } else {
        report = dma::run_batch(bus, clock, image, hz, true, None, &mut dma::Polled);
        if report.safe_to_close() {
            // Never inspect output while DMA may still own it. The ordinary
            // descriptor arena and its guards have already been verified.
            report.result = output.results().unwrap_or([u64::MAX; 2]);
            report.expected = [
                scanout_image::pixel_word(0, true),
                scanout_image::pixel_word(scanout_image::PIXEL_WORDS / 2, true),
            ];
            if report.code() == 0x30f {
                match output.inspect(true) {
                    Ok(None) => {}
                    Ok(mismatch) => {
                        report.mismatch = mismatch;
                        report.verified = false;
                    }
                    Err(_) => report.verified = false,
                }
                if !report.verified || report.result != report.expected {
                    report.verified = false;
                    report.error = Some(Error::Memory);
                    report.phase = dma::Phase::Verify;
                }
            }
        }
    }
    result.scanout = Some(report);
    result
}
