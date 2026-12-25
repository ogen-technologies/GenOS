//! First trusted fragment execution through the existing bounded DMA owner.
use super::{
    arena::Memory,
    dma::{self, Completion, Report},
    dma_image::Image,
    memory::{Error, Registers},
    power::Counter,
    shader_code,
};
pub struct Result {
    pub baseline: Report,
    pub fragment: Option<Report>,
    /// Post-retirement readback only. Unknown is distinct from unchanged.
    pub code_unchanged: Option<bool>,
    /// Public heap cursors, exposed only after successful retirement and all
    /// pixel, immutable-memory and guard checks. Never a partial success.
    pub heap_cursors: Option<[u64; 2]>,
}
impl Result {
    pub fn passed(&self) -> bool {
        self.baseline.code() == 0x30f
            && self.fragment.is_some_and(|r| r.code() == 0x30f)
            && self.code_unchanged == Some(true)
    }
}
pub fn run(
    bus: &mut impl Registers,
    clock: &mut impl Counter,
    image: &mut Image<'_, impl Memory>,
    code: &mut shader_code::Image<'_, impl Memory>,
    hz: u64,
    completion: &mut impl Completion,
) -> Result {
    let baseline = dma::run_batch(bus, clock, image, hz, true, None, completion);
    if baseline.code() != 0x30f {
        return Result {
            baseline,
            fragment: None,
            code_unchanged: None,
            heap_cursors: None,
        };
    }
    if code.verify().is_err() || image.prepare_shader(code.kind()).is_err() {
        let mut fragment = Report::denied();
        fragment.error = Some(Error::Memory);
        return Result {
            baseline,
            fragment: Some(fragment),
            code_unchanged: None,
            heap_cursors: None,
        };
    }
    let fragment = dma::run_batch(bus, clock, image, hz, false, None, completion);
    let code_unchanged = fragment
        .safe_to_close()
        .then(|| code.verify_retired().is_ok());
    Result {
        baseline,
        fragment: Some(fragment),
        code_unchanged,
        heap_cursors: if fragment.code() == 0x30f && code_unchanged == Some(true) {
            code.retired_heap()
        } else {
            None
        },
    }
}
