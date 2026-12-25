//! True separable backdrop blur. Work is done at 1/4 resolution and cached;
//! glyphs and foreground icons are composited afterwards and stay sharp.
use crate::{HEIGHT, PIXELS, WIDTH, raster::blend};
use gen_graphics::cpu::{Kernel, Portable, mix_span};
pub const SMALL_W: usize = WIDTH / 4;
pub const SMALL_H: usize = HEIGHT / 4;
pub const SMALL_PIXELS: usize = SMALL_W * SMALL_H;
pub const LENS_CACHE_PIXELS: usize = 160 * 160;
pub const CACHE_PIXELS: usize = PIXELS * 3
    + SMALL_PIXELS * 2
    + LENS_CACHE_PIXELS
    + crate::task_surfaces::CACHE
    + crate::OPTICAL_CACHE_WORDS;

pub fn wallpaper(out: &mut [u32]) {
    wallpaper_palette(out, gen_desktop::appearance::Palette::ORIGINAL);
}
// Public immutable geometry (3 * WIDTH * 4 bytes), shared by every palette.
// Hoist the costly X divisions out of colour editing and boot-time generation.
static ORB_X: [[i32; WIDTH]; 3] = {
    let geometry = [(420, 430), (-70, 360), (380, 400)];
    let mut rows = [[0; WIDTH]; 3];
    let mut orb = 0;
    while orb < 3 {
        let mut x = 0;
        while x < WIDTH {
            let dx = x as i32 - geometry[orb].0;
            rows[orb][x] = dx * dx * 256 / (geometry[orb].1 * geometry[orb].1);
            x += 1;
        }
        orb += 1;
    }
    rows
};
pub fn wallpaper_palette(out: &mut [u32], palette: gen_desktop::appearance::Palette) {
    use gen_desktop::appearance::ColorTarget as C;
    let colors = [
        palette.color(C::OrbOne).value(),
        palette.color(C::OrbTwo).value(),
        palette.color(C::OrbThree).value(),
    ];
    for y in 0..HEIGHT {
        let base = blend(
            palette.color(C::Top).value(),
            palette.color(C::Bottom).value(),
            (y * 90 / HEIGHT) as u8,
        );
        let normalized_y = (y * 800 / HEIGHT) as i32;
        let ys = [(100, 480), (380, 440), (760, 360)].map(|(cy, ry)| {
            let dy = normalized_y - cy;
            dy * dy * 256 / (ry * ry)
        });
        let curve = (normalized_y - 220) * (normalized_y - 220) / 1800 - 80;
        let grain_y = (y as u32).wrapping_mul(668265263);
        for x in 0..WIDTH {
            let mut color = base;
            for (i, amount) in [160, 165, 190].into_iter().enumerate() {
                let distance = ORB_X[i][x] + ys[i];
                let fall = (256 - distance).clamp(0, 256) as u32;
                color = blend(color, colors[i], (fall * fall * amount / (256 * 256)) as u8);
            }
            // Fine flowing strands give the translucent material a visible backdrop.
            let line = (x as i32 + curve).rem_euclid(94);
            if line < 2 {
                color = blend(color, palette.color(C::Strands).value(), 10);
            }
            let grain = ((x as u32).wrapping_mul(374761393).wrapping_add(grain_y))
                .wrapping_mul(1274126177)
                >> 29;
            color = blend(color, palette.color(C::Grain).value(), grain as u8);
            out[y * WIDTH + x] = color;
        }
    }
}
pub fn blur(source: &[u32], out: &mut [u32], small: &mut [u32], scratch: &mut [u32]) {
    blur_with_kernel(source, out, small, scratch, &Portable);
}
pub fn soft_blur(source: &[u32], out: &mut [u32], small: &mut [u32], scratch: &mut [u32]) {
    soft_blur_with_kernel(source, out, small, scratch, &Portable);
}
pub fn blur_with_kernel(
    source: &[u32],
    out: &mut [u32],
    small: &mut [u32],
    scratch: &mut [u32],
    kernel: &dyn Kernel,
) {
    filter(source, out, small, scratch, 4, 2, kernel);
}
pub fn soft_blur_with_kernel(
    source: &[u32],
    out: &mut [u32],
    small: &mut [u32],
    scratch: &mut [u32],
    kernel: &dyn Kernel,
) {
    filter(source, out, small, scratch, 1, 1, kernel);
}
/// Balanced materials keep text behind a sheet unreadable while spending a
/// quarter of the quarter-resolution blur area. Four samples per 8x8 block;
/// bounded clamped upsampling handles heights that are only multiples of four.
pub fn balanced_blur(source: &[u32], out: &mut [u32], small: &mut [u32], scratch: &mut [u32]) {
    balanced_blur_with_kernel(source, out, small, scratch, &Portable);
}
pub fn balanced_blur_with_kernel(
    source: &[u32],
    out: &mut [u32],
    small: &mut [u32],
    scratch: &mut [u32],
    kernel: &dyn Kernel,
) {
    let (w, h) = (WIDTH.div_ceil(8), HEIGHT.div_ceil(8));
    assert!(
        source.len() >= PIXELS
            && out.len() >= PIXELS
            && small.len() >= w * h
            && scratch.len() >= w * h
    );
    for y in 0..h {
        for x in 0..w {
            let (mut r, mut g, mut b) = (0, 0, 0);
            for dy in [2, 6] {
                for dx in [2, 6] {
                    let c =
                        source[(y * 8 + dy).min(HEIGHT - 1) * WIDTH + (x * 8 + dx).min(WIDTH - 1)];
                    r += (c >> 16) & 255;
                    g += (c >> 8) & 255;
                    b += c & 255;
                }
            }
            small[y * w + x] = ((r / 4) << 16) | ((g / 4) << 8) | (b / 4);
        }
    }
    for _ in 0..2 {
        pass(small, scratch, w, h, false, 2);
        pass(scratch, small, w, h, true, 2);
    }
    upsample::<8>(small, out, scratch, w, h, kernel);
}
#[allow(clippy::too_many_arguments)] // Bounded cache, blur geometry and optional CPU kernel.
fn filter(
    source: &[u32],
    out: &mut [u32],
    small: &mut [u32],
    scratch: &mut [u32],
    radius: i32,
    passes: usize,
    kernel: &dyn Kernel,
) {
    assert!(
        source.len() >= PIXELS
            && out.len() >= PIXELS
            && small.len() >= SMALL_PIXELS
            && scratch.len() >= SMALL_PIXELS
    );
    for y in 0..SMALL_H {
        for x in 0..SMALL_W {
            let (mut r, mut g, mut b) = (0, 0, 0);
            for dy in 0..4 {
                for dx in 0..4 {
                    let c = source[(y * 4 + dy) * WIDTH + x * 4 + dx];
                    r += (c >> 16) & 255;
                    g += (c >> 8) & 255;
                    b += c & 255;
                }
            }
            small[y * SMALL_W + x] = ((r / 16) << 16) | ((g / 16) << 8) | (b / 16);
        }
    }
    for _ in 0..passes {
        pass(small, scratch, SMALL_W, SMALL_H, false, radius);
        pass(scratch, small, SMALL_W, SMALL_H, true, radius);
    }
    upsample::<4>(small, out, scratch, SMALL_W, SMALL_H, kernel);
}

/// Reuse horizontal interpolation across the four/eight destination rows that
/// share it. Scratch already belongs to the blur; no new retained allocation.
fn upsample<const STEP: usize>(
    source: &[u32],
    out: &mut [u32],
    scratch: &mut [u32],
    w: usize,
    h: usize,
    kernel: &dyn Kernel,
) {
    assert!(scratch.len() >= WIDTH * 2);
    let (mut top, mut bottom) = scratch[..WIDTH * 2].split_at_mut(WIDTH);
    let mut last = usize::MAX;
    let horizontal = |row: usize, into: &mut [u32]| {
        let row = &source[row * w..(row + 1) * w];
        for (x, p) in into.iter_mut().enumerate() {
            *p = blend(
                row[x / STEP],
                row[(x / STEP + 1).min(w - 1)],
                (x % STEP * (256 / STEP)) as u8,
            );
        }
    };
    horizontal(0, bottom);
    for (y, output) in out[..PIXELS].chunks_exact_mut(WIDTH).enumerate() {
        let row = y / STEP;
        if row != last {
            core::mem::swap(&mut top, &mut bottom);
            horizontal((row + 1).min(h - 1), bottom);
            last = row;
        }
        mix_span(kernel, output, top, bottom, (y % STEP * (256 / STEP)) as u8);
    }
}
fn pass(source: &[u32], out: &mut [u32], width: usize, height: usize, vertical: bool, radius: i32) {
    let diameter = radius * 2 + 1;
    let (lines, length) = if vertical {
        (width, height)
    } else {
        (height, width)
    };
    for line in 0..lines {
        let index = |at: usize| {
            if vertical {
                at * width + line
            } else {
                line * width + at
            }
        };
        let (mut r, mut g, mut b) = (0i32, 0i32, 0i32);
        for offset in -radius..=radius {
            let c = source[index(offset.clamp(0, length as i32 - 1) as usize)];
            r += ((c >> 16) & 255) as i32;
            g += ((c >> 8) & 255) as i32;
            b += (c & 255) as i32;
        }
        for at in 0..length {
            out[index(at)] = (((r / diameter) as u32) << 16)
                | (((g / diameter) as u32) << 8)
                | (b / diameter) as u32;
            let old = source[index((at as i32 - radius).max(0) as usize)];
            let new = source[index((at + radius as usize + 1).min(length - 1))];
            r += ((new >> 16) & 255) as i32 - ((old >> 16) & 255) as i32;
            g += ((new >> 8) & 255) as i32 - ((old >> 8) & 255) as i32;
            b += (new & 255) as i32 - (old & 255) as i32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    #[test]
    fn palette_generation_keeps_the_original_field_and_every_integer_rounding() {
        use gen_desktop::appearance::{ColorTarget as C, Theme, Visual};
        let mut out = vec![0; PIXELS];
        for theme in Theme::ALL {
            let p = theme.apply(Visual::DEFAULT).wallpaper;
            wallpaper_palette(&mut out, p);
            for y in 0..HEIGHT {
                for x in 0..WIDTH {
                    let mut expected = blend(
                        p.color(C::Top).value(),
                        p.color(C::Bottom).value(),
                        (y * 90 / HEIGHT) as u8,
                    );
                    for (cx, cy, rx, ry, color, amount) in [
                        (420, 100, 430, 480, C::OrbOne, 160),
                        (-70, 380, 360, 440, C::OrbTwo, 165),
                        (380, 760, 400, 360, C::OrbThree, 190),
                    ] {
                        let dx = x as i32 - cx;
                        let dy = (y * 800 / HEIGHT) as i32 - cy;
                        let d = dx * dx * 256 / (rx * rx) + dy * dy * 256 / (ry * ry);
                        let fall = (256 - d).clamp(0, 256) as u32;
                        expected = blend(
                            expected,
                            p.color(color).value(),
                            (fall * fall * amount / (256 * 256)) as u8,
                        );
                    }
                    let ny = (y * 800 / HEIGHT) as i32;
                    let curve = (ny - 220) * (ny - 220) / 1800 - 80;
                    if (x as i32 + curve).rem_euclid(94) < 2 {
                        expected = blend(expected, p.color(C::Strands).value(), 10);
                    }
                    let grain = (x as u32)
                        .wrapping_mul(374761393)
                        .wrapping_add((y as u32).wrapping_mul(668265263))
                        .wrapping_mul(1274126177)
                        >> 29;
                    expected = blend(expected, p.color(C::Grain).value(), grain as u8);
                    assert_eq!(out[y * WIDTH + x], expected, "{theme:?} {x},{y}");
                }
            }
        }
    }
    fn verify<const STEP: usize>() {
        let (w, h) = (WIDTH.div_ceil(STEP), HEIGHT.div_ceil(STEP));
        let source: alloc::vec::Vec<_> = (0..(w * h) as u32)
            .map(|i| i.wrapping_mul(0x1234567))
            .collect();
        let mut actual = vec![0x9abcdef0; PIXELS + 7];
        let mut scratch = vec![0x89abcdef; WIDTH * 2 + 11];
        upsample::<STEP>(&source, &mut actual, &mut scratch, w, h, &Portable);
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let (x0, y0) = (x / STEP, y / STEP);
                let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
                let mix_x = (x % STEP * (256 / STEP)) as u8;
                let expected = blend(
                    blend(source[y0 * w + x0], source[y0 * w + x1], mix_x),
                    blend(source[y1 * w + x0], source[y1 * w + x1], mix_x),
                    (y % STEP * (256 / STEP)) as u8,
                );
                assert_eq!(actual[y * WIDTH + x], expected, "step={STEP}, x={x}, y={y}");
            }
        }
        assert!(actual[PIXELS..].iter().all(|&p| p == 0x9abcdef0));
        assert!(scratch[WIDTH * 2..].iter().all(|&p| p == 0x89abcdef));
    }
    #[test]
    fn reusable_rows_match_the_previous_full_resolution_filter_with_guards() {
        verify::<4>();
        verify::<8>();
    }
}
