//! An exterior-only material: bounded perimeter work, no filled rectangle
//! underneath a translucent preview, and no allocation or blur pass.
use super::{Canvas, Draw, Primitive, Rect, blend, blend_span, rounded::Rows, sqrt};
impl Canvas<'_> {
    pub fn shadow(&mut self, bounds: Rect, radius: i32, spread: i32, alpha: u8) {
        self.shadow_impl(bounds, radius, spread, alpha, true);
    }
    fn shadow_impl(&mut self, bounds: Rect, radius: i32, spread: i32, alpha: u8, spans: bool) {
        if self.opacity == 0
            || alpha == 0
            || self.graphics_mode().minimal_motion()
            || bounds.w <= 0
            || bounds.h <= 0
            || !(1..=24).contains(&spread)
        {
            return;
        }
        let (spread, alpha) = if self.graphics_mode().optics() {
            (spread, alpha)
        } else {
            ((spread / 2).max(1), alpha / 2)
        };
        if u16::from(alpha) * u16::from(self.opacity) < 255 {
            return;
        }
        let radius = radius.clamp(0, bounds.w.min(bounds.h) / 2);
        let (Some(x), Some(y), Some(w), Some(h)) = (
            bounds.x.checked_sub(spread),
            bounds.y.checked_sub(spread),
            bounds.w.checked_add(spread * 2),
            bounds.h.checked_add(spread * 2),
        ) else {
            return;
        };
        if w > 4096 || h > 4096 {
            return;
        }
        let outer = Rect::new(x, y, w, h);
        if self.painter.is_some() {
            let saved = self.clip;
            let cap = radius + spread;
            // Disjoint strips omit the rectangular core before fragment work.
            for strip in [
                Rect::new(x, y, w, cap),
                Rect::new(x, y + h - cap, w, cap),
                Rect::new(x, y + cap, cap, h - 2 * cap),
                Rect::new(x + w - cap, y + cap, cap, h - 2 * cap),
            ] {
                self.set_clip(saved);
                self.clip_content(strip);
                self.record(Draw {
                    primitive: Primitive::Shadow,
                    bounds: outer,
                    alpha,
                    parameters: [radius + spread, spread, 0, 0, 0, 0],
                    ..Draw::default()
                });
            }
            self.set_clip(saved);
            return;
        }
        let mut inner =
            Rows::new(bounds, radius, (self.offset_x, self.offset_y), self.clip).peekable();
        let cx = (i64::from(bounds.x) + i64::from(self.offset_x)) * 256 + i64::from(bounds.w) * 128;
        let cy = (i64::from(bounds.y) + i64::from(self.offset_y)) * 256 + i64::from(bounds.h) * 128;
        let rx = i64::from(bounds.w) * 128 - i64::from(radius) * 256;
        let ry = i64::from(bounds.h) * 128 - i64::from(radius) * 256;
        let reach = i64::from(spread) * 256;
        let opacity = self.opacity;
        let opacity_at = |distance: i64, cover: u32| {
            let fall = (reach - distance).clamp(0, reach) * 256 / reach;
            (u64::from(alpha) * fall as u64 * fall as u64 * u64::from(cover) * u64::from(opacity)
                / (256 * 256 * 256 * 256 * 255u64)) as u8
        };
        let left = i64::from(bounds.x) + i64::from(self.offset_x);
        for row in Rows::new(
            outer,
            radius + spread,
            (self.offset_x, self.offset_y),
            self.clip,
        ) {
            let hole = if inner.peek().is_some_and(|r| r.y == row.y) {
                inner.next()
            } else {
                None
            };
            let whole = hole.map(|r| r.whole()).unwrap_or(row.x1..row.x1);
            let first = whole.start.clamp(row.x0, row.x1);
            let end = whole.end.clamp(first, row.x1);
            let qy = (row.y as i64 * 256 + 128 - cy).abs() - ry;
            for range in [row.x0..first, end..row.x1] {
                // The straight part of the top/bottom penumbra has identical
                // distance and coverage on this row. Compute its alpha once.
                let middle = if spans && hole.is_none() {
                    let start = (left + i64::from(radius))
                        .clamp(range.start as i64, range.end as i64)
                        as usize;
                    let end = (left + i64::from(bounds.w - radius))
                        .clamp(start as i64, range.end as i64)
                        as usize;
                    start..end
                } else {
                    range.start..range.start
                };
                if !middle.is_empty() {
                    blend_span(
                        self.kernel,
                        &mut self.pixels
                            [row.y * self.width + middle.start..row.y * self.width + middle.end],
                        0,
                        opacity_at(qy - i64::from(radius) * 256, 256 * 256),
                    );
                }
                for x in (range.start..middle.start).chain(middle.end..range.end) {
                    let qx = (x as i64 * 256 + 128 - cx).abs() - rx;
                    let distance = if spans && (qx <= 0 || qy <= 0) {
                        qx.max(qy)
                    } else {
                        i64::from(sqrt((qx.max(0).pow(2) + qy.max(0).pow(2)) as u64))
                            + qx.max(qy).min(0)
                    } - i64::from(radius) * 256;
                    let cover = row.coverage(x) * (256 - hole.map_or(0, |r| r.coverage(x)));
                    let a = opacity_at(distance, cover);
                    let index = row.y * self.width + x;
                    self.pixels[index] = blend(self.pixels[index], 0, a);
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
    fn straight_penumbra_matches_the_original_distance_field() {
        for r in [
            Rect::new(13, 17, 69, 76),
            Rect::new(-24, -11, 119, 76),
            Rect::new(6, 4, 1, 2),
        ] {
            for radius in [0, 1, 14, 41] {
                for spread in [1, 7, 24] {
                    for opacity in [1, 77, 255] {
                        for mode in gen_system::graphics::Mode::ALL {
                            let mut a = vec![0x89124567; 96 * 101 + 7];
                            let mut b = a.clone();
                            for (p, spans) in [(&mut a, true), (&mut b, false)] {
                                let mut c =
                                    Canvas::new(p, 96, 101).unwrap().with_graphics_mode(mode);
                                c.opacity = opacity;
                                c.offset_x = 5;
                                c.offset_y = -7;
                                c.set_clip(Rect::new(3, 2, 89, 94));
                                c.shadow_impl(r, radius, spread, 128, spans);
                            }
                            assert_eq!(
                                a, b,
                                "{r:?} radius={radius} spread={spread} opacity={opacity} mode={mode:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}
