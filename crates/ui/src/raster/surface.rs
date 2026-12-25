//! Exact retained-surface filtering with bounded axis plans. Coordinates are
//! evaluated per column/row, never divided again for every sampled pixel.
use super::{
    Canvas, Rect, blend,
    rounded::{Row, Rows},
};
use gen_graphics::cpu::sampling::{Plan, Sample, sample_span};
use gen_graphics::cpu::{Kernel, mix_surface_span};
const STRIP: usize = 256;
#[derive(Clone, Copy, Default)]
struct Axis {
    first: u16,
    second: u16,
    weight: u8,
}

/// Borrowed horizontal samples. The vertical filter writes directly to the
/// destination; only partially covered edge pixels need scalar composition.
struct Samples<'a> {
    upper: &'a [u32],
    lower: &'a [u32],
    weight: u8,
}
impl Samples<'_> {
    fn paint(self, kernel: &dyn Kernel, output: &mut [u32], row: Row, opacity: u8) {
        let whole = row.whole();
        let range = whole.start - row.x0..whole.end - row.x0;
        mix_surface_span(
            kernel,
            &mut output[range.clone()],
            &self.upper[range.clone()],
            &self.lower[range],
            self.weight,
            opacity,
        );
        for range in [row.x0..whole.start, whole.end..row.x1] {
            for x in range {
                let i = x - row.x0;
                let alpha = (row.coverage(x) * u32::from(opacity) / 256) as u8;
                let sample = blend(self.upper[i], self.lower[i], self.weight);
                output[i] = blend(output[i], sample, alpha);
            }
        }
    }
}

impl Axis {
    fn at(pixel: i64, origin: i64, size: i32, crop: i32, length: i32) -> Self {
        let q = (((pixel - origin) * 2 + 1) * i64::from(length) * 128 / i64::from(size) - 128)
            .clamp(0, i64::from(length - 1) * 256);
        let first = crop + (q / 256) as i32;
        Self {
            first: first as u16,
            second: (first + 1).min(crop + length - 1) as u16,
            weight: (q % 256) as u8,
        }
    }
}
impl Canvas<'_> {
    pub(super) fn resample(
        &mut self,
        bounds: Rect,
        pixels: &[u32],
        dimensions: (usize, usize),
        crop: Rect,
        radius: i32,
    ) {
        let (width, height) = dimensions;
        if self.opacity == 0
            || bounds.w <= 0
            || bounds.h <= 0
            || width == 0
            || height == 0
            || width > 4096
            || height > 4096
            || pixels.len() < width * height
            || crop.x < 0
            || crop.y < 0
            || crop.w <= 0
            || crop.h <= 0
            || i64::from(crop.x) + i64::from(crop.w) > width as i64
            || i64::from(crop.y) + i64::from(crop.h) > height as i64
        {
            return;
        }
        let left = i64::from(bounds.x) + i64::from(self.offset_x);
        let top = i64::from(bounds.y) + i64::from(self.offset_y);
        let (clip_left, clip_top, clip_right, clip_bottom) = self.clip_edges();
        let start = left.clamp(clip_left, clip_right) as usize;
        let end = (left + i64::from(bounds.w)).clamp(clip_left, clip_right) as usize;
        if start == end || top >= clip_bottom || top + i64::from(bounds.h) <= clip_top {
            return;
        }
        let aligned = crop.w == bounds.w && crop.h == bounds.h;
        let mut samples = [Sample::default(); STRIP];
        // Temporary rows can contain private app pixels. Wipe the bounded
        // stack scratch on return, even when the compiler could elide a fill.
        let mut horizontal_rows = zeroize::Zeroizing::new([0u32; STRIP * 2]);
        for band in (start..end).step_by(STRIP) {
            let count = (end - band).min(STRIP);
            if !aligned {
                for (i, p) in samples[..count].iter_mut().enumerate() {
                    let x = Axis::at((band + i) as i64, left, bounds.w, crop.x, crop.w);
                    *p = Sample::new(x.first, x.second, x.weight);
                }
            }
            // Bounds/crop validation above makes every source index valid.
            // Keep this proof in the shared plan, outside all row loops.
            let plan = Plan::new(&samples[..count], width).expect("validated surface strip");
            let (mut upper, mut lower) = horizontal_rows.split_at_mut(STRIP);
            let (mut upper_index, mut lower_index) = (None, None);
            let horizontal = |index: u16, output: &mut [u32]| {
                let source = &pixels[usize::from(index) * width..(usize::from(index) + 1) * width];
                sample_span(self.kernel, &mut output[..count], source, &plan);
            };
            let clip = Rect::new(band as i32, self.clip.y, count as i32, self.clip.h);
            for row in Rows::new(bounds, radius, (self.offset_x, self.offset_y), clip) {
                if row.x0 == row.x1 {
                    continue;
                }
                let y = Axis::at(row.y as i64, top, bounds.h, crop.y, crop.h);
                let a = &pixels[usize::from(y.first) * width..(usize::from(y.first) + 1) * width];
                let samples = if aligned {
                    let x = (i64::from(crop.x) + row.x0 as i64 - left) as usize;
                    let input = &a[x..x + row.x1 - row.x0];
                    Samples {
                        upper: input,
                        lower: input,
                        weight: 0,
                    }
                } else {
                    if lower_index == Some(y.first) {
                        core::mem::swap(&mut upper, &mut lower);
                        core::mem::swap(&mut upper_index, &mut lower_index);
                    }
                    if upper_index != Some(y.first) {
                        horizontal(y.first, upper);
                        upper_index = Some(y.first);
                    }
                    let range = row.x0 - band..row.x1 - band;
                    if y.weight == 0 {
                        let input = &upper[range];
                        Samples {
                            upper: input,
                            lower: input,
                            weight: 0,
                        }
                    } else {
                        if lower_index != Some(y.second) {
                            horizontal(y.second, lower);
                            lower_index = Some(y.second);
                        }
                        Samples {
                            upper: &upper[range.clone()],
                            lower: &lower[range],
                            weight: y.weight,
                        }
                    }
                };
                let output =
                    &mut self.pixels[row.y * self.width + row.x0..row.y * self.width + row.x1];
                samples.paint(self.kernel, output, row, self.opacity);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    #[test]
    fn planned_surfaces_match_the_original_sampler_across_strips_edges_crops_and_opacity() {
        let source: alloc::vec::Vec<_> = (0..480 * 800u32)
            .map(|i| i.wrapping_mul(0x9abcdef1))
            .collect();
        for (r, crop, offset, radius) in [
            (
                Rect::new(-19, 9, 449, 263),
                Rect::new(7, 3, 461, 783),
                (0, 0),
                57,
            ),
            (
                Rect::new(14, 30, 304, 506),
                Rect::new(0, 0, 480, 800),
                (-12, -21),
                28,
            ),
            (
                Rect::new(8, 13, 450, 230),
                Rect::new(23, 29, 450, 230),
                (11, -9),
                17,
            ),
            (
                Rect::new(-20, -18, 337, 219),
                Rect::new(6, 8, 1, 1),
                (0, 0),
                15,
            ),
            (
                Rect::new(i32::MAX, 10, 305, 251),
                Rect::new(0, 0, 480, 800),
                (i32::MIN, 0),
                12,
            ),
        ] {
            for opacity in [0, 1, 91, 254, 255] {
                let mut actual = vec![0x8a317def; 481 * 273 + 11];
                let mut expected = actual.clone();
                for (out, reference) in [(&mut actual, false), (&mut expected, true)] {
                    let mut c = Canvas::new(out, 481, 273).unwrap();
                    c.offset_x = offset.0;
                    c.offset_y = offset.1;
                    c.opacity = opacity;
                    c.set_clip(Rect::new(3, 6, 475, 260));
                    if reference {
                        let left = i64::from(r.x) + i64::from(offset.0);
                        let top = i64::from(r.y) + i64::from(offset.1);
                        c.rounded(r, radius, |x, y| {
                            let sx = ((((x as i64 - left) * 2 + 1) * i64::from(crop.w) * 128
                                / i64::from(r.w))
                                - 128)
                                .clamp(0, i64::from(crop.w - 1) * 256);
                            let sy = ((((y as i64 - top) * 2 + 1) * i64::from(crop.h) * 128
                                / i64::from(r.h))
                                - 128)
                                .clamp(0, i64::from(crop.h - 1) * 256);
                            let x0 = crop.x as usize + (sx / 256) as usize;
                            let y0 = crop.y as usize + (sy / 256) as usize;
                            let x1 = (x0 + 1).min((crop.x + crop.w - 1) as usize);
                            let y1 = (y0 + 1).min((crop.y + crop.h - 1) as usize);
                            (
                                blend(
                                    blend(
                                        source[y0 * 480 + x0],
                                        source[y0 * 480 + x1],
                                        (sx % 256) as u8,
                                    ),
                                    blend(
                                        source[y1 * 480 + x0],
                                        source[y1 * 480 + x1],
                                        (sx % 256) as u8,
                                    ),
                                    (sy % 256) as u8,
                                ),
                                255,
                            )
                        });
                    } else {
                        c.resample(r, &source, (480, 800), crop, radius);
                    }
                }
                assert_eq!(
                    actual, expected,
                    "bounds={r:?}, crop={crop:?}, opacity={opacity}"
                );
            }
        }
    }
    #[test]
    fn invalid_crops_and_overflowing_extents_are_rejected_without_writes() {
        let mut pixels = [0x123456; 64];
        let source = [0; 64];
        for crop in [
            Rect::new(i32::MAX, 0, 17, 8),
            Rect::new(0, i32::MAX, 8, 17),
            Rect::new(-1, 0, 8, 8),
            Rect::new(0, 0, 0, 8),
        ] {
            Canvas::new(&mut pixels, 8, 8).unwrap().resample(
                Rect::new(0, 0, 8, 8),
                &source,
                (8, 8),
                crop,
                2,
            );
            assert_eq!(pixels, [0x123456; 64]);
        }
    }
}
