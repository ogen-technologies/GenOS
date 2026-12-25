//! Checked horizontal sampling plans. Validate geometry once per strip, then
//! reuse it for every source row; native kernels never trust unchecked indices.
use super::{Kernel, Weights};

/// ABI shared with the optional ARM64 gather routine: two u16 indices at byte
/// offsets 0 and 2, followed by a u8 weight at offset 4; six bytes per sample.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Sample {
    first: u16,
    second: u16,
    weight: u8,
}
impl Sample {
    pub const fn new(first: u16, second: u16, weight: u8) -> Self {
        Self {
            first,
            second,
            weight,
        }
    }
}
const _: () = {
    assert!(core::mem::size_of::<Sample>() == 6);
    assert!(core::mem::offset_of!(Sample, first) == 0);
    assert!(core::mem::offset_of!(Sample, second) == 2);
    assert!(core::mem::offset_of!(Sample, weight) == 4);
};

pub struct Plan<'a> {
    samples: &'a [Sample],
    source_len: usize,
}
impl<'a> Plan<'a> {
    pub fn new(samples: &'a [Sample], source_len: usize) -> Option<Self> {
        if source_len == 0
            || source_len > usize::from(u16::MAX) + 1
            || samples
                .iter()
                .any(|s| usize::from(s.first) >= source_len || usize::from(s.second) >= source_len)
        {
            return None;
        }
        Some(Self {
            samples,
            source_len,
        })
    }
    pub fn fits(&self, source_len: usize, output_len: usize) -> bool {
        source_len >= self.source_len && output_len <= self.samples.len()
    }
    pub fn samples(&self) -> &[Sample] {
        self.samples
    }
}

/// Output is RGB even at the zero-weight endpoint. Surface compositing always
/// discards source high bytes; filtering them earlier removes a branch without
/// changing any destination pixel, including partially covered rounded edges.
pub fn sample_span(kernel: &dyn Kernel, output: &mut [u32], source: &[u32], plan: &Plan<'_>) {
    if !plan.fits(source.len(), output.len()) {
        return;
    }
    let n = kernel.sample(output, source, plan);
    let n = if n <= output.len() { n } else { 0 };
    for (out, sample) in output[n..].iter_mut().zip(&plan.samples[n..]) {
        let foreground = if sample.weight == 0 {
            0
        } else {
            u32::from(sample.weight) + 1
        };
        let weights = Weights {
            foreground,
            background: 256 - foreground,
        };
        *out = weights.apply(
            source[usize::from(sample.first)],
            source[usize::from(sample.second)],
        );
    }
}
