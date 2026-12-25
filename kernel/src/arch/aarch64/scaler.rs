//! Optional exact integer Advanced SIMD rows, with a soft-float Rust ABI.
//! No vector state crosses a preemption point or becomes accessible to EL0.
#[cfg(any(target_feature = "neon", target_feature = "fp-armv8"))]
compile_error!("Scoped CPU rows require the kernel's soft-float target without global FP/SIMD");
use crate::scheduler::InterruptGuard;
use core::{
    arch::{asm, global_asm},
    ops::Range,
};
global_asm!(include_str!("scaler.S"), options(raw));
#[cfg(feature = "cpu-scaler-selftest")]
pub mod selftest;
unsafe extern "C" {
    fn ogen_scale_8_5(source: *const u32, target: *mut u32, blocks: usize);
    fn ogen_scale_vertical(
        top: *const u32,
        bottom: *const u32,
        target: *mut u32,
        blocks: usize,
        fraction: u64,
    );
}
pub struct Kernel {
    pub(super) available: bool,
    scoped: bool,
}
impl Kernel {
    pub fn detect() -> Self {
        let features: u64;
        unsafe {
            asm!("mrs {}, id_aa64pfr0_el1",out(reg)features,options(nomem,nostack,preserves_flags));
        }
        Self {
            available: features >> 20 & 15 != 15 && features >> 16 & 15 != 15,
            scoped: false,
        }
    }
}
pub(super) struct SimdScope {
    cpacr: u64,
    _irq: InterruptGuard,
}
impl SimdScope {
    pub(super) fn new() -> Self {
        let irq = InterruptGuard::new();
        let cpacr: u64;
        unsafe {
            asm!("mrs {}, cpacr_el1",out(reg)cpacr,options(nostack,preserves_flags));
            asm!("msr cpacr_el1, {}","isb",in(reg)(cpacr & !(3 << 20)) | (1 << 20),options(nostack,preserves_flags));
        }
        Self { cpacr, _irq: irq }
    }
}
impl Drop for SimdScope {
    fn drop(&mut self) {
        // Assembly clears its caller-saved vector scratch before returning.
        // Revoke access before restoring the prior interrupt mask.
        unsafe {
            asm!("msr cpacr_el1, {}","isb",in(reg)self.cpacr,options(nostack,preserves_flags));
        }
    }
}
impl gen_hal::scale::Kernel for Kernel {
    fn batch(&self, operation: impl FnOnce(&Self)) {
        if !self.available {
            operation(self);
            return;
        }
        let _scope = SimdScope::new();
        operation(&Self {
            available: true,
            scoped: true,
        });
    }
    fn horizontal(
        &self,
        source: &[u32],
        target: &mut [u32],
        left: usize,
        width: usize,
    ) -> Range<usize> {
        if !self.available
            || !source.len().is_multiple_of(5)
            || source.len().checked_mul(8).map(|v| v / 5) != Some(width)
        {
            return 0..0;
        }
        let Some(end) = left.checked_add(target.len()).filter(|&v| v <= width) else {
            return 0..0;
        };
        // Global phase matters for regional damage. Keep clamped edge blocks
        // scalar, and only load complete 8-pixel source windows inside the row.
        let start = left.div_ceil(8).saturating_mul(8).max(8);
        let right = (end / 8 * 8).min(width.saturating_sub(8));
        if right <= start || right - start < 32 {
            return 0..0;
        }
        let offset = start / 8 * 5 - 1;
        let last = (right / 8 - 1) * 5 - 1;
        if last.checked_add(8).is_none_or(|v| v > source.len()) {
            return 0..0;
        }
        let _scope = (!self.scoped).then(SimdScope::new);
        // SAFETY: disjoint borrowed slices, all 32-byte reads and writes were
        // bounded above, positive block count. Only caller-saved vectors used;
        // soft-float kernel/user code cannot own live SIMD state.
        unsafe {
            ogen_scale_8_5(
                source.as_ptr().add(offset),
                target.as_mut_ptr().add(start - left),
                (right - start) / 8,
            );
        }
        start - left..right - left
    }
    fn vertical(&self, top: &[u32], bottom: &[u32], target: &mut [u32], fraction: u16) -> usize {
        let count = target.len() / 8 * 8;
        if !self.available
            || count < 32
            || top.len() < count
            || bottom.len() < count
            || !(1..=255).contains(&fraction)
        {
            return 0;
        }
        let _scope = (!self.scoped).then(SimdScope::new);
        // SAFETY: complete disjoint output prefix and two readable prefixes;
        // integer interpolation with bounded complementary byte weights.
        unsafe {
            ogen_scale_vertical(
                top.as_ptr(),
                bottom.as_ptr(),
                target.as_mut_ptr(),
                count / 8,
                u64::from(fraction),
            );
        }
        count
    }
}
