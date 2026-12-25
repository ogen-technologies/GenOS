//! Clamped public-field translation. Interiors keep the shared SIMD span path;
//! only the at-most-18-pixel edge is replicated. No pixels or plans are retained.
use super::*;
use gen_graphics::wallpaper::Offset;

fn interior(left: usize, right: usize, width: usize, dx: i32) -> (usize, usize) {
    let start = (left as i32).max(-dx).clamp(left as i32, right as i32) as usize;
    let end = (right as i32)
        .min(width as i32 - dx)
        .clamp(start as i32, right as i32) as usize;
    (start, end)
}
impl Canvas<'_> {
    pub(super) fn wallpaper_rows(
        &mut self,
        sharp: &[u32],
        frost: &[u32],
        blur: u8,
        darkness: u8,
        offset: Offset,
    ) {
        let (left, top, right, bottom) = self.clip_edges();
        let (left, right) = (left as usize, right as usize);
        let (start, end) = interior(left, right, self.width, offset.x);
        for y in top as usize..bottom as usize {
            let sy = (y as i32 + offset.y).clamp(0, self.height as i32 - 1) as usize * self.width;
            let source = (start as i32 + offset.x).clamp(0, self.width as i32 - 1) as usize + sy;
            let out = &mut self.pixels[y * self.width..(y + 1) * self.width];
            wallpaper_span(
                self.kernel,
                &mut out[start..end],
                &sharp[source..source + end - start],
                &frost[source..source + end - start],
                blur,
                darkness,
            );
            for (range, x) in [(left..start, 0), (end..right, self.width - 1)] {
                if !range.is_empty() {
                    out[range].fill(blend(
                        blend(sharp[sy + x], frost[sy + x], blur),
                        0,
                        darkness,
                    ));
                }
            }
        }
    }
    pub(super) fn shifted_backdrop_rows(
        &mut self,
        source: &[u32],
        darkness: u8,
        alpha: u8,
        offset: Offset,
    ) {
        let (left, top, right, bottom) = self.clip_edges();
        let x0 = i64::from(self.offset_x).clamp(left, right) as usize;
        let x1 = (i64::from(self.offset_x) + self.width as i64).clamp(left, right) as usize;
        let y0 = i64::from(self.offset_y).clamp(top, bottom) as usize;
        let y1 = (i64::from(self.offset_y) + self.height as i64).clamp(top, bottom) as usize;
        let (start, end) = interior(x0, x1, self.width, offset.x);
        for y in y0..y1 {
            let sy = (y as i32 + offset.y).clamp(0, self.height as i32 - 1) as usize * self.width;
            let sx = (start as i32 + offset.x).clamp(0, self.width as i32 - 1) as usize + sy;
            let out = &mut self.pixels[y * self.width..(y + 1) * self.width];
            let (output, input) = (&mut out[start..end], &source[sx..sx + end - start]);
            let n = self.kernel.backdrop(output, input, darkness, alpha);
            let n = if n <= output.len() { n } else { 0 };
            for (p, s) in output[n..].iter_mut().zip(&input[n..]) {
                *p = blend(*p, blend(*s, 0, darkness), alpha);
            }
            for (range, x) in [(x0..start, 0), (end..x1, self.width - 1)] {
                let color = blend(source[sy + x], 0, darkness);
                for pixel in &mut out[range] {
                    *pixel = blend(*pixel, color, alpha);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    #[test]
    fn clamped_public_spans_match_scalar_sampling_and_private_sources_never_shift() {
        let (w, h) = (96, 64);
        let sharp: alloc::vec::Vec<_> = (0..w * h)
            .map(|i| 0x112233 + (i as u32 * 37) % 0x666666)
            .collect();
        let frost: alloc::vec::Vec<_> = (0..w * h)
            .map(|i| 0x223344 + (i as u32 * 19) % 0x444444)
            .collect();
        for dx in [-18, 0, 18] {
            for dy in [-6, 0, 6] {
                for private in [false, true] {
                    for clip in [
                        Rect::new(0, 0, w as i32, h as i32),
                        Rect::new(-4, 8, 78, 44),
                        Rect::new(200, 200, 0, 0),
                    ] {
                        let mut out = vec![0x123456; w * h];
                        let offset = Offset { x: dx, y: dy };
                        let pair = if private {
                            MaterialBackdrop::composed(
                                Backdrop::Pixels(&sharp),
                                Backdrop::Pixels(&frost),
                            )
                        } else {
                            MaterialBackdrop::new(
                                Backdrop::Pixels(&sharp),
                                Backdrop::Pixels(&frost),
                            )
                        };
                        let actual_clip;
                        {
                            let mut c = Canvas::new(&mut out, w, h)
                                .unwrap()
                                .with_material_backdrop(pair)
                                .with_visual(gen_desktop::appearance::Visual::DEFAULT, offset);
                            c.set_clip(clip);
                            actual_clip = c.clip();
                            c.wallpaper(&sharp, Backdrop::Pixels(&frost), 127, 61);
                        }
                        for y in 0..h {
                            for x in 0..w {
                                let at = y * w + x;
                                let mut expected = 0x123456;
                                if actual_clip.contains(x as i32, y as i32) {
                                    let (sx, sy) = if private {
                                        (x, y)
                                    } else {
                                        (
                                            (x as i32 + dx).clamp(0, w as i32 - 1) as usize,
                                            (y as i32 + dy).clamp(0, h as i32 - 1) as usize,
                                        )
                                    };
                                    expected = blend(
                                        blend(sharp[sy * w + sx], frost[sy * w + sx], 127),
                                        0,
                                        61,
                                    );
                                }
                                assert_eq!(
                                    out[at], expected,
                                    "private={private} offset={offset:?} clip={clip:?} {x},{y}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}
