//! Integer, pixel-centred bilinear sampling. No allocation or floating point.
//! The rational axis accumulator avoids a division for each destination pixel.
use crate::{PixelRect, viewport::Viewport};
use core::ops::Range;

/// Optional bounded row kernels. Implementations must match Q8 interpolation
/// exactly (RGB, rounding +128, unused byte zero). A handled range is relative
/// to the destination slice; scalar sampling covers everything outside it.
/// Callbacks run once per cached row/strip, never once per pixel.
pub trait Kernel {
    /// One bounded tile: at most eight destination rows of a 256-pixel strip.
    /// Architecture code may amortize a state transition within this tile.
    fn batch(&self, operation: impl FnOnce(&Self))
    where
        Self: Sized,
    {
        operation(self);
    }
    fn horizontal(
        &self,
        _source: &[u32],
        _target: &mut [u32],
        _left: usize,
        _width: usize,
    ) -> Range<usize> {
        0..0
    }
    /// Return the filtered prefix length; scalar code covers any tail.
    fn vertical(
        &self,
        _top: &[u32],
        _bottom: &[u32],
        _target: &mut [u32],
        _fraction: u16,
    ) -> usize {
        0
    }
}
pub struct Portable;
impl Kernel for Portable {}

#[derive(Clone, Copy)]
struct Sample {
    lo: u16,
    hi: u16,
    fraction: u16,
}

struct Axis {
    position: u32,
    remainder: u32,
    step: u32,
    remainder_step: u32,
    denominator: u32,
    last: usize,
    remaining: usize,
}
impl Axis {
    /// Call only after the surface has validated dimensions in 1..=8192.
    fn new(source: usize, target: usize, start: usize) -> Self {
        let numerator = (2 * start as u64 + 1) * source as u64 * 128;
        let denominator = target as u64;
        let step = source as u32 * 256;
        Self {
            position: (numerator / denominator) as u32,
            remainder: (numerator % denominator) as u32,
            step: step / target as u32,
            remainder_step: step % target as u32,
            denominator: target as u32,
            last: source - 1,
            remaining: target - start,
        }
    }
}
impl Iterator for Axis {
    type Item = Sample;
    fn next(&mut self) -> Option<Sample> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;
        let coordinate = self.position.saturating_sub(128);
        let lo = (coordinate as usize >> 8).min(self.last);
        let sample = Sample {
            lo: lo as u16,
            hi: (lo + 1).min(self.last) as u16,
            fraction: (coordinate & 255) as u16,
        };
        self.position += self.step;
        self.remainder += self.remainder_step;
        if self.remainder >= self.denominator {
            self.position += 1;
            self.remainder -= self.denominator;
        }
        Some(sample)
    }
}

#[inline]
fn mix(a: u32, b: u32, fraction: u32) -> u32 {
    let inverse = 256 - fraction;
    // Complementary weights in 0..=256 bound RB to 0xff80ff80, G to 0x00ff8000.
    // Explicit wrapping avoids redundant overflow branches in the pixel loop;
    // neither sum actually wraps for the bounded fractions supplied by Axis.
    let rb = ((a & 0xff00ff)
        .wrapping_mul(inverse)
        .wrapping_add((b & 0xff00ff).wrapping_mul(fraction))
        .wrapping_add(0x00800080)
        >> 8)
        & 0xff00ff;
    let g = ((a & 0x00ff00)
        .wrapping_mul(inverse)
        .wrapping_add((b & 0x00ff00).wrapping_mul(fraction))
        .wrapping_add(0x00008000)
        >> 8)
        & 0x00ff00;
    rb | g
}

/// Interior groups at an exact rational density share the same pixel-centred
/// Q8 phases. Edges and incomplete groups stay on the ordinary clamped map.
fn periodic<const OUT: usize, const IN: usize, const WINDOW: usize>(
    source: &[u32],
    target: &mut [u32],
    left: usize,
    width: usize,
    group: impl Fn(&[u32; WINDOW]) -> [u32; OUT],
) -> Range<usize> {
    const {
        assert!(OUT > IN && WINDOW == IN + 2);
    }
    let first = left.div_ceil(OUT).max(1);
    let end = ((left + target.len()) / OUT).min((width / OUT).saturating_sub(1));
    if first >= end {
        return 0..0;
    }
    let done = first * OUT - left..end * OUT - left;
    let input = &source[first * IN - 1..];
    for (out, window) in target[done.clone()]
        .chunks_exact_mut(OUT)
        .zip(input.windows(WINDOW).step_by(IN))
    {
        out.copy_from_slice(&group(
            window.first_chunk().expect("complete source window"),
        ));
    }
    done
}

fn horizontal(
    source: &[u32],
    samples: &[Sample],
    target: &mut [u32],
    left: usize,
    width: usize,
    kernel: &impl Kernel,
) {
    let mut done = kernel.horizontal(source, target, left, width);
    // For output i in a group, the source coordinate in Q8 is
    // floor((2*i+1)*IN*128/OUT) - 128. The window begins one pixel before
    // the group. Keeping these phases explicit lets the compiler share loads
    // and process all outputs without a loop over per-pixel indices.
    if done == (0..0) {
        if source.len() * 3 == width * 2 {
            done = periodic::<3, 2, 4>(source, target, left, width, |&[a, b, c, d]| {
                [mix(a, b, 213), mix(b, c, 128), mix(c, d, 42)]
            });
        } else if source.len() * 9 == width * 4 {
            done = periodic::<9, 4, 6>(source, target, left, width, |&[a, b, c, d, e, f]| {
                [
                    mix(a, b, 184),
                    mix(b, c, 42),
                    mix(b, c, 156),
                    mix(c, d, 14),
                    mix(c, d, 128),
                    mix(c, d, 241),
                    mix(d, e, 99),
                    mix(d, e, 213),
                    mix(e, f, 71),
                ]
            });
        }
    }
    // An invalid capability response never becomes unchecked indexing.
    let done = if done.start <= done.end && done.end <= target.len() {
        done
    } else {
        0..0
    };
    for range in [0..done.start, done.end..target.len()] {
        for (pixel, x) in target[range.clone()].iter_mut().zip(&samples[range]) {
            *pixel = mix(
                source[usize::from(x.lo)],
                source[usize::from(x.hi)],
                u32::from(x.fraction),
            );
        }
    }
}

/// Reuse two horizontally filtered rows and a column map, in bounded strips.
/// Scratch is 3.5 KiB regardless of display size; shared source rows are sampled
/// once instead of repeating four-pixel interpolation for every output pixel.
#[allow(clippy::too_many_arguments)] // Explicit source/target geometry and row kernel.
pub(crate) fn blit(
    source: &[u32],
    source_size: (usize, usize),
    target: &mut [u32],
    stride: usize,
    viewport: Viewport,
    area: PixelRect,
    kernel: &impl Kernel,
) {
    const STRIP: usize = 256;
    let (width, height) = source_size;
    let mut columns = [Sample {
        lo: 0,
        hi: 0,
        fraction: 0,
    }; STRIP];
    let mut rows = [0; STRIP * 2];
    for left in (area.x..area.x + area.width).step_by(STRIP) {
        let count = (area.x + area.width - left).min(STRIP);
        for (entry, sample) in
            columns[..count]
                .iter_mut()
                .zip(Axis::new(width, viewport.width, left))
        {
            *entry = sample;
        }
        let (mut top, mut bottom) = rows.split_at_mut(STRIP);
        let (mut top_index, mut bottom_index) = (None, None);
        let mut scanlines =
            (area.y..area.y + area.height).zip(Axis::new(height, viewport.height, area.y));
        for _ in (0..area.height).step_by(8) {
            kernel.batch(|kernel| {
                for _ in 0..8 {
                    let Some((y, sample)) = scanlines.next() else {
                        break;
                    };
                    if bottom_index == Some(sample.lo) {
                        core::mem::swap(&mut top, &mut bottom);
                        core::mem::swap(&mut top_index, &mut bottom_index);
                    }
                    if top_index != Some(sample.lo) {
                        let start = usize::from(sample.lo) * width;
                        horizontal(
                            &source[start..start + width],
                            &columns[..count],
                            &mut top[..count],
                            left,
                            viewport.width,
                            kernel,
                        );
                        top_index = Some(sample.lo);
                    }
                    let start = (y + viewport.top) * stride + viewport.left + left;
                    let output = &mut target[start..start + count];
                    if sample.lo == sample.hi || sample.fraction == 0 {
                        output.copy_from_slice(&top[..count]);
                        continue;
                    }
                    if bottom_index != Some(sample.hi) {
                        let start = usize::from(sample.hi) * width;
                        horizontal(
                            &source[start..start + width],
                            &columns[..count],
                            &mut bottom[..count],
                            left,
                            viewport.width,
                            kernel,
                        );
                        bottom_index = Some(sample.hi);
                    }
                    let done =
                        kernel.vertical(&top[..count], &bottom[..count], output, sample.fraction);
                    let done = if done <= count { done } else { 0 };
                    for ((pixel, a), b) in output
                        .iter_mut()
                        .zip(top.iter())
                        .zip(bottom.iter())
                        .skip(done)
                    {
                        *pixel = mix(*a, *b, u32::from(sample.fraction));
                    }
                }
            });
        }
    }
}
