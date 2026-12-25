//! Radial glow: constant interior spans and a bounded fading perimeter.
use super::coverage::circle_span;
use super::rounded::Rows;
use super::*;
impl Canvas<'_> {
    /// Soft circular falloff from squared distance, without blur or scratch RAM.
    pub fn halo(&mut self, center: (i32, i32), radius: i32, spread: i32, color: u32, alpha: u8) {
        if self.opacity == 0 || alpha == 0 {
            return;
        }
        let spread = match self.graphics {
            gen_system::graphics::Mode::Maximum => spread,
            gen_system::graphics::Mode::Balanced => (spread / 2).max(1),
            gen_system::graphics::Mode::Low => return,
        };
        if [center.0, center.1]
            .iter()
            .any(|v| !(-8192..=8192).contains(v))
            || !(1..=4096).contains(&radius)
            || !(1..=64).contains(&spread)
        {
            return;
        }
        let outer = radius + spread;
        if self.painter.is_some()
            && self.record(Draw {
                primitive: Primitive::Halo,
                bounds: Rect::new(center.0 - outer, center.1 - outer, outer * 2, outer * 2),
                top: color,
                bottom: color,
                alpha,
                parameters: [radius, spread, 0, 0, 0, 0],
                ..Draw::default()
            })
        {
            return;
        }
        let inner_sq = i64::from(radius * 2).pow(2);
        let outer_sq = i64::from(outer * 2).pow(2);
        let span = outer_sq - inner_sq;
        let cx = (i64::from(center.0) + i64::from(self.offset_x)) * 2;
        let cy = (i64::from(center.1) + i64::from(self.offset_y)) * 2;
        let opacity = (u16::from(alpha) * u16::from(self.opacity) / 255) as u8;
        for row in Rows::new(
            Rect::new(center.0 - outer, center.1 - outer, outer * 2, outer * 2),
            0,
            (self.offset_x, self.offset_y),
            self.clip,
        ) {
            let dy = row.y as i64 * 2 + 1 - cy;
            let outer_span =
                circle_span(cx * 128, dy * 128, i64::from(outer) * 256, row.x0..row.x1);
            let inner_span = circle_span(
                cx * 128,
                dy * 128,
                i64::from(radius) * 256,
                outer_span.clone(),
            );
            blend_span(
                self.kernel,
                &mut self.pixels
                    [row.y * self.width + inner_span.start..row.y * self.width + inner_span.end],
                color,
                opacity,
            );
            for x in (outer_span.start..inner_span.start).chain(inner_span.end..outer_span.end) {
                let dx = x as i64 * 2 + 1 - cx;
                let falloff = (outer_sq - dx * dx - dy * dy).clamp(0, span) * 255 / span;
                let a = (i64::from(alpha) * falloff * falloff / (255 * 255)) as u16;
                let a = (a * u16::from(self.opacity) / 255) as u8;
                let p = &mut self.pixels[row.y * self.width + x];
                *p = blend(*p, color, a);
            }
        }
    }
}
