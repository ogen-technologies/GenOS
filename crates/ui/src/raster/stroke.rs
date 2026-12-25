//! Exact Q8 strokes with bounded, clipped scanline coverage.
use super::coverage::circle_span;
use super::rounded::Rows;
use super::*;
impl Canvas<'_> {
    /// Smooth circular stroke in Q8 coordinates; no polygon approximation.
    pub fn stroke_circle(
        &mut self,
        cx: i32,
        cy: i32,
        radius: i32,
        stroke: i32,
        color: u32,
        alpha: u8,
    ) {
        if self.opacity == 0
            || alpha == 0
            || [cx, cy]
                .iter()
                .any(|v| !(-8192 * 256..=8192 * 256).contains(v))
            || !(1..=4096 * 256).contains(&radius)
            || !(1..=16 * 256).contains(&stroke)
        {
            return;
        }
        let reach = radius + stroke / 2 + 128;
        if self.painter.is_some()
            && self.record(Draw {
                primitive: Primitive::Ring,
                bounds: Rect::new(
                    (cx - reach) / 256,
                    (cy - reach) / 256,
                    (reach * 2 + 255) / 256,
                    (reach * 2 + 255) / 256,
                ),
                top: color,
                bottom: color,
                alpha,
                parameters: [
                    cx.saturating_add(self.offset_x.saturating_mul(256)),
                    cy.saturating_add(self.offset_y.saturating_mul(256)),
                    radius,
                    stroke,
                    0,
                    0,
                ],
                ..Draw::default()
            })
        {
            return;
        }
        let left = (cx - reach).div_euclid(256);
        let top = (cy - reach).div_euclid(256);
        let right = (cx + reach + 255).div_euclid(256);
        let bottom = (cy + reach + 255).div_euclid(256);
        let cx = i64::from(cx) + i64::from(self.offset_x) * 256;
        let cy = i64::from(cy) + i64::from(self.offset_y) * 256;
        let half = i64::from(stroke / 2 + 128);
        let inner = (i64::from(radius) - half).max(0);
        for row in Rows::new(
            Rect::new(left, top, right - left, bottom - top),
            0,
            (self.offset_x, self.offset_y),
            self.clip,
        ) {
            let dy = row.y as i64 * 256 + 128 - cy;
            let outer = circle_span(cx, dy, i64::from(reach), row.x0..row.x1);
            let hole = circle_span(cx, dy, inner, outer.clone());
            for x in (outer.start..hole.start).chain(hole.end..outer.end) {
                let dx = x as i64 * 256 + 128 - cx;
                let distance = i64::from(sqrt((dx * dx + dy * dy) as u64));
                let coverage = (half - (distance - i64::from(radius)).abs()).clamp(0, 256);
                let a = (i64::from(alpha) * coverage / 256) as u16;
                let a = (a * u16::from(self.opacity) / 255) as u8;
                let p = &mut self.pixels[row.y * self.width + x];
                *p = blend(*p, color, a);
            }
        }
    }
    /// Uniform rounded stroke in Q8 coordinates, including diagonal end caps.
    pub fn stroke_line(
        &mut self,
        from: (i32, i32),
        to: (i32, i32),
        stroke: i32,
        color: u32,
        alpha: u8,
    ) {
        if self.opacity == 0
            || alpha == 0
            || [from.0, from.1, to.0, to.1]
                .iter()
                .any(|v| !(-8192 * 256..=8192 * 256).contains(v))
            || !(1..=16 * 256).contains(&stroke)
        {
            return;
        }
        let reach = stroke / 2 + 128;
        let left = (from.0.min(to.0) - reach).div_euclid(256);
        let top = (from.1.min(to.1) - reach).div_euclid(256);
        let right = (from.0.max(to.0) + reach + 255).div_euclid(256);
        let bottom = (from.1.max(to.1) + reach + 255).div_euclid(256);
        if self.painter.is_some()
            && self.record(Draw {
                primitive: Primitive::Line,
                bounds: Rect::new(left, top, right - left, bottom - top),
                top: color,
                bottom: color,
                alpha,
                parameters: [
                    from.0.saturating_add(self.offset_x.saturating_mul(256)),
                    from.1.saturating_add(self.offset_y.saturating_mul(256)),
                    to.0.saturating_add(self.offset_x.saturating_mul(256)),
                    to.1.saturating_add(self.offset_y.saturating_mul(256)),
                    stroke,
                    0,
                ],
                ..Draw::default()
            })
        {
            return;
        }
        let ax = i64::from(from.0) + i64::from(self.offset_x) * 256;
        let ay = i64::from(from.1) + i64::from(self.offset_y) * 256;
        let vx = i64::from(to.0 - from.0);
        let vy = i64::from(to.1 - from.1);
        let length = (vx * vx + vy * vy).max(1);
        // Projection rounds each coordinate towards zero. Its point can be
        // <sqrt(2) Q8 units away from the ideal segment, hence the conservative
        // two-unit margin. This clips work, without changing pixel coverage.
        let root = i64::from(sqrt(length as u64));
        let ceil_length = root + i64::from(root * root < length);
        let cross_limit = i64::from(reach + 2) * ceil_length;
        let outside = i64::from(reach).pow(2);
        let inside = i64::from((reach - 256).max(0)).pow(2);
        for row in Rows::new(
            Rect::new(left, top, right - left, bottom - top),
            0,
            (self.offset_x, self.offset_y),
            self.clip,
        ) {
            let py = row.y as i64 * 256 + 128 - ay;
            let mut span = row.x0..row.x1;
            if vy != 0 {
                let center = ((ax - 128) * vy + py * vx) * vy.signum();
                let denominator = vy.abs() * 256;
                span.start = (center - cross_limit + denominator - 1)
                    .div_euclid(denominator)
                    .clamp(span.start as i64, span.end as i64)
                    as usize;
                span.end = ((center + cross_limit).div_euclid(denominator) + 1)
                    .clamp(span.start as i64, span.end as i64) as usize;
            }
            for x in span {
                let px = x as i64 * 256 + 128 - ax;
                let dot = px * vx + py * vy;
                let (dx, dy) = if dot <= 0 {
                    (px, py)
                } else if dot >= length {
                    (px - vx, py - vy)
                } else {
                    let t = dot * 65536 / length;
                    (px - vx * t / 65536, py - vy * t / 65536)
                };
                let distance = dx * dx + dy * dy;
                if distance >= outside {
                    continue;
                }
                let coverage = if reach >= 256 && distance <= inside {
                    256
                } else {
                    (i64::from(reach) - i64::from(sqrt(distance as u64))).clamp(0, 256)
                };
                let a = (i64::from(alpha) * coverage / 256) as u16;
                let a = (a * u16::from(self.opacity) / 255) as u8;
                let p = &mut self.pixels[row.y * self.width + x];
                *p = blend(*p, color, a);
            }
        }
    }
}
