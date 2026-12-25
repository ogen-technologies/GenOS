//! Exact alpha compositing rows, sharing the scaler's EL1 SIMD scope.
use super::scaler::{Kernel, SimdScope};
use core::arch::global_asm;
// Filtering is more work than a fill: bound the interrupt-masked prefix even
// for future callers with wider rows. The UI already submits 256-pixel strips.
const FILTER_PIXELS: usize = 256;
global_asm!(include_str!("raster.S"), options(raw));
unsafe extern "C" {
    fn ogen_sample_surface(
        pixels: *mut u32,
        source: *const u32,
        samples: *const gen_graphics::cpu::sampling::Sample,
        blocks: usize,
    );
    fn ogen_mix_surface(
        pixels: *mut u32,
        a: *const u32,
        b: *const u32,
        blocks: usize,
        mix: u64,
        alpha: u64,
    );
    fn ogen_wallpaper(
        pixels: *mut u32,
        sharp: *const u32,
        frost: *const u32,
        blocks: usize,
        blur: u64,
        dark_factor: u64,
    );
    fn ogen_blend_surface(
        pixels: *mut u32,
        source: *const u32,
        blocks: usize,
        tint: u64,
        tint_alpha: u64,
        alpha: u64,
    );
    fn ogen_blend_color(pixels: *mut u32, blocks: usize, color: u64, alpha: u64);
    fn ogen_blend_backdrop(
        pixels: *mut u32,
        source: *const u32,
        blocks: usize,
        dark_factor: u64,
        alpha: u64,
    );
}
impl gen_graphics::cpu::Kernel for Kernel {
    fn sample(
        &self,
        pixels: &mut [u32],
        source: &[u32],
        plan: &gen_graphics::cpu::sampling::Plan<'_>,
    ) -> usize {
        let count = pixels.len().min(FILTER_PIXELS) / 4 * 4;
        if !self.available || count < 32 || !plan.fits(source.len(), pixels.len()) {
            return 0;
        }
        let _scope = SimdScope::new();
        // SAFETY: immutable Plan validates every index once and its source/output
        // extents are checked above. The six-byte sample ABI has static layout
        // assertions. Complete four-pixel blocks, no source overread at edges.
        unsafe {
            ogen_sample_surface(
                pixels.as_mut_ptr(),
                source.as_ptr(),
                plan.samples().as_ptr(),
                count / 4,
            );
        }
        count
    }
    fn mix_surface(&self, pixels: &mut [u32], a: &[u32], b: &[u32], mix: u8, alpha: u8) -> usize {
        let count = pixels.len().min(FILTER_PIXELS) / 4 * 4;
        if !self.available
            || count < 32
            || a.len() < count
            || b.len() < count
            || !(1..=254).contains(&mix)
            || !(1..=254).contains(&alpha)
        {
            return 0;
        }
        let _scope = SimdScope::new();
        // SAFETY: validated readable prefixes, disjoint mutable output and
        // complete four-pixel blocks. Both blends narrow independently.
        unsafe {
            ogen_mix_surface(
                pixels.as_mut_ptr(),
                a.as_ptr(),
                b.as_ptr(),
                count / 4,
                u64::from(mix),
                u64::from(alpha),
            );
        }
        count
    }
    fn wallpaper(
        &self,
        pixels: &mut [u32],
        sharp: &[u32],
        frost: &[u32],
        blur: u8,
        darkness: u8,
    ) -> usize {
        let count = pixels.len() / 4 * 4;
        if !self.available
            || count < 32
            || sharp.len() < count
            || frost.len() < count
            || !(1..=254).contains(&blur)
        {
            return 0;
        }
        let dark = if darkness == 0 {
            256
        } else {
            255 - u64::from(darkness)
        };
        let _scope = SimdScope::new();
        // SAFETY: validated readable source prefixes, disjoint writable output,
        // complete four-pixel blocks; narrowing matches the two scalar blends.
        unsafe {
            ogen_wallpaper(
                pixels.as_mut_ptr(),
                sharp.as_ptr(),
                frost.as_ptr(),
                count / 4,
                u64::from(blur),
                dark,
            );
        }
        count
    }
    fn surface(
        &self,
        pixels: &mut [u32],
        source: &[u32],
        tint: u32,
        tint_alpha: u8,
        alpha: u8,
    ) -> usize {
        let count = pixels.len() / 4 * 4;
        if !self.available || count < 32 || source.len() < count || alpha == 0 {
            return 0;
        }
        let _scope = SimdScope::new();
        // SAFETY: complete disjoint output/source prefixes. Both blend stages
        // narrow separately; high byte and every endpoint match scalar RGB.
        unsafe {
            ogen_blend_surface(
                pixels.as_mut_ptr(),
                source.as_ptr(),
                count / 4,
                u64::from(tint),
                u64::from(tint_alpha),
                u64::from(alpha),
            );
        }
        count
    }
    fn blend_color(&self, pixels: &mut [u32], color: u32, alpha: u8) -> usize {
        let count = pixels.len() / 8 * 8;
        if !self.available || count < 32 || !(1..=254).contains(&alpha) {
            return 0;
        }
        let _scope = SimdScope::new();
        // SAFETY: disjoint in-place span, complete 8-pixel blocks, positive
        // complementary byte weights. The entire row precedes IRQ restoration.
        unsafe {
            ogen_blend_color(
                pixels.as_mut_ptr(),
                count / 8,
                u64::from(color),
                u64::from(alpha),
            );
        }
        count
    }
    fn backdrop(&self, pixels: &mut [u32], source: &[u32], darkness: u8, alpha: u8) -> usize {
        let count = pixels.len() / 4 * 4;
        if !self.available || count < 32 || source.len() < count || alpha == 0 {
            return 0;
        }
        let dark_factor = if darkness == 0 {
            256
        } else {
            255 - u64::from(darkness)
        };
        let _scope = SimdScope::new();
        // SAFETY: read/write output and disjoint readable source prefix; Q8
        // narrowing order is identical to two scalar blends, including endpoints.
        unsafe {
            ogen_blend_backdrop(
                pixels.as_mut_ptr(),
                source.as_ptr(),
                count / 4,
                dark_factor,
                u64::from(alpha),
            );
        }
        count
    }
}
