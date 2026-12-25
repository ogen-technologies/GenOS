//! Bounded integer pixel kernels. The normal kernel and application ABI is soft-float.
use core::ops::Range;
#[path = "pixel_rows.rs"]
mod rows;

pub struct Kernel {
    vectors: bool,
    _cpu0: core::marker::PhantomData<*mut ()>,
}
impl Kernel {
    pub fn detect() -> Self {
        #[cfg(target_os = "none")]
        let vectors = super::pixel_context::acquire();
        #[cfg(not(target_os = "none"))]
        let vectors = true;
        Self {
            vectors,
            _cpu0: core::marker::PhantomData,
        }
    }
}
#[cfg(target_os = "none")]
impl Drop for Kernel {
    fn drop(&mut self) {
        if self.vectors {
            super::pixel_context::release();
        }
    }
}
impl gen_graphics::cpu::Kernel for Kernel {
    fn blend_color(&self, out: &mut [u32], color: u32, alpha: u8) -> usize {
        let n = out.len().min(4096) / 4 * 4;
        if !self.vectors || n < 32 || alpha == 0 {
            return 0;
        }
        let pixels = out.as_mut_ptr();
        // Source and destination are exactly the same range; every block is
        // loaded before it is stored.
        unsafe { rows::ogen_x86_tint(pixels, pixels, n / 4, color, u32::from(alpha) + 1, 256) };
        n
    }
    fn surface(&self, out: &mut [u32], source: &[u32], color: u32, tint: u8, alpha: u8) -> usize {
        let n = out.len().min(source.len()).min(4096) / 4 * 4;
        if !self.vectors || n < 32 || alpha == 0 {
            return 0;
        }
        let weight = if tint == 0 { 0 } else { u32::from(tint) + 1 };
        unsafe {
            rows::ogen_x86_tint(
                source.as_ptr(),
                out.as_mut_ptr(),
                n / 4,
                color,
                weight,
                u32::from(alpha) + 1,
            )
        };
        n
    }
    fn backdrop(&self, out: &mut [u32], source: &[u32], darkness: u8, alpha: u8) -> usize {
        self.surface(out, source, 0, darkness, alpha)
    }
    fn wallpaper(
        &self,
        out: &mut [u32],
        sharp: &[u32],
        frost: &[u32],
        blur: u8,
        darkness: u8,
    ) -> usize {
        let n = out.len().min(sharp.len()).min(frost.len()).min(4096) / 4 * 4;
        if !self.vectors || n < 64 || blur == 0 {
            return 0;
        }
        unsafe {
            rows::ogen_x86_wallpaper(
                sharp.as_ptr(),
                frost.as_ptr(),
                out.as_mut_ptr(),
                n / 4,
                u32::from(blur) + 1,
                if darkness == 0 {
                    256
                } else {
                    255 - u32::from(darkness)
                },
            )
        };
        n
    }
}
impl gen_hal::scale::Kernel for Kernel {
    fn horizontal(
        &self,
        source: &[u32],
        target: &mut [u32],
        left: usize,
        width: usize,
    ) -> Range<usize> {
        if !self.vectors || !width.is_multiple_of(3) || source.len() != width / 3 * 2 {
            return 0..0;
        }
        let Some(end) = left.checked_add(target.len()).filter(|&v| v <= width) else {
            return 0..0;
        };
        let start = left.div_ceil(12).max(1) * 12;
        if start >= end {
            return 0..0;
        }
        let offset = start / 3 * 2 - 1;
        // The final shuffle loads four source pixels at block start + 7.
        let blocks = ((end - start) / 12)
            .min(source.len().saturating_sub(offset + 3) / 8)
            .min(32);
        if blocks == 0 {
            return 0..0;
        }
        let at = start - left;
        unsafe {
            rows::ogen_x86_horizontal(
                source.as_ptr().add(offset),
                target.as_mut_ptr().add(at),
                blocks,
            );
        }
        at..at + blocks * 12
    }
    fn vertical(&self, top: &[u32], bottom: &[u32], target: &mut [u32], fraction: u16) -> usize {
        if fraction > 255 {
            return 0;
        }
        let count = top.len().min(bottom.len()).min(target.len()) / 2 * 2;
        let vector = count.min(2048) / 4 * 4;
        let handled = if self.vectors && vector >= 32 {
            unsafe {
                rows::ogen_x86_vertical(
                    top.as_ptr(),
                    bottom.as_ptr(),
                    target.as_mut_ptr(),
                    vector / 4,
                    u32::from(fraction),
                );
            }
            vector
        } else {
            0
        };
        let f = u64::from(fraction);
        let inverse = 256 - f;
        for ((out, a), b) in target[handled..count]
            .chunks_exact_mut(2)
            .zip(top[handled..count].chunks_exact(2))
            .zip(bottom[handled..count].chunks_exact(2))
        {
            let a = u64::from(a[0]) | (u64::from(a[1]) << 32);
            let b = u64::from(b[0]) | (u64::from(b[1]) << 32);
            // Each 16-bit lane sums complementary weights <=256, plus 128:
            // at most 65,408. Carries cannot cross lanes or overflow u64.
            let rb = (a & 0x00ff00ff00ff00ff)
                .wrapping_mul(inverse)
                .wrapping_add((b & 0x00ff00ff00ff00ff).wrapping_mul(f))
                .wrapping_add(0x0080008000800080);
            let g = (a & 0x0000ff000000ff00)
                .wrapping_mul(inverse)
                .wrapping_add((b & 0x0000ff000000ff00).wrapping_mul(f))
                .wrapping_add(0x0000800000008000);
            let pixels = ((rb >> 8) & 0x00ff00ff00ff00ff) | ((g >> 8) & 0x0000ff000000ff00);
            out[0] = pixels as u32;
            out[1] = (pixels >> 32) as u32;
        }
        count
    }
}
