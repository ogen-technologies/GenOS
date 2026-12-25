//! Frozen scalar raster contract from before the scanline optimization.
use super::*;
use alloc::vec;
impl Canvas<'_> {
    /// Smooth circular stroke in Q8 coordinates; no polygon approximation.
    fn reference_stroke_circle(
        &mut self,
        cx: i32,
        cy: i32,
        radius: i32,
        stroke: i32,
        color: u32,
        alpha: u8,
    ) {
        if [cx, cy]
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
        self.rounded(
            Rect::new(left, top, right - left, bottom - top),
            0,
            |x, y| {
                let dx = x as i64 * 256 + 128 - cx;
                let dy = y as i64 * 256 + 128 - cy;
                let distance = i64::from(sqrt((dx * dx + dy * dy) as u64));
                let coverage = (i64::from(stroke / 2 + 128) - (distance - i64::from(radius)).abs())
                    .clamp(0, 256);
                (color, (i64::from(alpha) * coverage / 256) as u8)
            },
        );
    }
    /// Uniform rounded stroke in Q8 coordinates, including diagonal end caps.
    fn reference_stroke_line(
        &mut self,
        from: (i32, i32),
        to: (i32, i32),
        stroke: i32,
        color: u32,
        alpha: u8,
    ) {
        if [from.0, from.1, to.0, to.1]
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
        self.rounded(
            Rect::new(left, top, right - left, bottom - top),
            0,
            |x, y| {
                let px = x as i64 * 256 + 128 - ax;
                let py = y as i64 * 256 + 128 - ay;
                let t = ((px * vx + py * vy) * 65536 / length).clamp(0, 65536);
                let dx = px - vx * t / 65536;
                let dy = py - vy * t / 65536;
                let coverage =
                    (i64::from(reach) - i64::from(sqrt((dx * dx + dy * dy) as u64))).clamp(0, 256);
                (color, (i64::from(alpha) * coverage / 256) as u8)
            },
        );
    }
    /// Soft circular falloff from squared distance, without blur or scratch RAM.
    fn reference_halo(
        &mut self,
        center: (i32, i32),
        radius: i32,
        spread: i32,
        color: u32,
        alpha: u8,
    ) {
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
        self.rounded(
            Rect::new(center.0 - outer, center.1 - outer, outer * 2, outer * 2),
            0,
            |x, y| {
                let dx = x as i64 * 2 + 1 - cx;
                let dy = y as i64 * 2 + 1 - cy;
                let falloff = (outer_sq - dx * dx - dy * dy).clamp(0, span) * 255 / span;
                (
                    color,
                    (i64::from(alpha) * falloff * falloff / (255 * 255)) as u8,
                )
            },
        );
    }
    fn reference_text(&mut self, x: i32, y: i32, text: &str, font: Font, color: u32) {
        if self.opacity == 0 {
            return;
        }
        let mut cursor = i64::from(x) * 64;
        for character in text.chars() {
            if cursor / 64 + i64::from(self.offset_x) >= self.width as i64 {
                break;
            }
            let glyph = typography::glyph_index(font, character);
            let (offset, w, h, left, top, advance) = typography::glyph_at(glyph);
            let gx = (cursor / 64 + i64::from(left)).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
            if self.painter.is_some()
                && self.record(Draw {
                    primitive: Primitive::Glyph,
                    bounds: Rect::new(gx, y.saturating_add(top), w as i32, h as i32),
                    top: color,
                    bottom: color,
                    alpha: 255,
                    image: ImageId::FONT,
                    parameters: [glyph as i32, 0, 0, 0, 0, 0],
                    ..Draw::default()
                })
            {
                cursor = cursor.saturating_add(i64::from(advance));
                continue;
            }
            for row in 0..h {
                for col in 0..w {
                    let alpha = typography::ALPHA[offset + row * w + col];
                    if alpha != 0 {
                        self.pixel(
                            gx.saturating_add(col as i32),
                            y.saturating_add(top).saturating_add(row as i32),
                            color,
                            alpha,
                        );
                    }
                }
            }
            cursor = cursor.saturating_add(i64::from(advance));
        }
    }
}

#[test]
fn bounded_vector_scanlines_match_the_original_pixel_sampler() {
    let (width, height) = (93, 97);
    let mut seed = 0x91c2a4b7u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for i in 0..360 {
        let a = (
            (next() % 160 * 256) as i32 - 30 * 256 + (next() % 256) as i32,
            (next() % 150 * 256) as i32 - 30 * 256 + (next() % 256) as i32,
        );
        let mut b = (
            (next() % 160 * 256) as i32 - 30 * 256,
            (next() % 150 * 256) as i32 - 30 * 256,
        );
        match i % 8 {
            0 => b = a,
            1 => b.0 = a.0,
            2 => b.1 = a.1,
            _ => {}
        }
        let radius = 1 + (next() % 24000) as i32;
        let stroke = 1 + (next() % 4096) as i32;
        let alpha = next() as u8;
        let opacity = [0, 1, 55, 254, 255][i % 5];
        for operation in 0..3 {
            let mut expected = vec![0x891b7aef; width * height + 11];
            let mut actual = expected.clone();
            for (p, reference) in [(&mut actual, false), (&mut expected, true)] {
                let mut c = Canvas::new(p, width, height)
                    .unwrap()
                    .with_graphics_mode(gen_system::graphics::Mode::ALL[i % 3]);
                c.offset_x = -11;
                c.offset_y = 7;
                c.opacity = opacity;
                c.set_clip(Rect::new(3, 2, 87, 89));
                match (operation, reference) {
                    (0, false) => c.stroke_circle(a.0, a.1, radius, stroke, 0x82137abd, alpha),
                    (0, true) => {
                        c.reference_stroke_circle(a.0, a.1, radius, stroke, 0x82137abd, alpha)
                    }
                    (1, false) => c.stroke_line(a, b, stroke, 0x82137abd, alpha),
                    (1, true) => c.reference_stroke_line(a, b, stroke, 0x82137abd, alpha),
                    (2, false) => c.halo(
                        (a.0 / 256, a.1 / 256),
                        radius / 256 + 1,
                        stroke % 64 + 1,
                        0x82137abd,
                        alpha,
                    ),
                    (2, true) => c.reference_halo(
                        (a.0 / 256, a.1 / 256),
                        radius / 256 + 1,
                        stroke % 64 + 1,
                        0x82137abd,
                        alpha,
                    ),
                    _ => unreachable!(),
                }
            }
            assert_eq!(
                actual, expected,
                "i={i} op={operation} a={a:?} b={b:?} radius={radius} stroke={stroke} alpha={alpha} opacity={opacity}"
            );
        }
    }
}

#[test]
fn clipped_glyph_rows_preserve_unicode_fallback_fractional_advances_and_saturation() {
    for font in [
        Font::Small,
        Font::Caption,
        Font::Body,
        Font::Label,
        Font::Title,
        Font::Heading,
        Font::Hero,
        Font::Clock,
    ] {
        for (x, y, ox, oy) in [
            (3, 7, 0, 0),
            (-21, -9, 11, 7),
            (80, 90, -23, -11),
            (i32::MAX - 8, i32::MAX - 4, -i32::MAX + 24, -i32::MAX + 18),
            (i32::MIN, i32::MIN, i32::MAX, i32::MAX),
        ] {
            for opacity in [0, 1, 83, 254, 255] {
                let mut expected = vec![0x89abcdef; 93 * 97 + 7];
                let mut actual = expected.clone();
                for (p, reference) in [(&mut actual, false), (&mut expected, true)] {
                    let mut c = Canvas::new(p, 93, 97).unwrap();
                    c.offset_x = ox;
                    c.offset_y = oy;
                    c.opacity = opacity;
                    c.set_clip(Rect::new(2, 3, 89, 91));
                    if reference {
                        c.reference_text(x, y, "OGEN ÉÀ — 18:59 ∞🦀!?", font, 0x8173a412);
                    } else {
                        c.text(x, y, "OGEN ÉÀ — 18:59 ∞🦀!?", font, 0x8173a412);
                    }
                }
                assert_eq!(
                    actual, expected,
                    "font={font:?} origin=({x},{y}) offset=({ox},{oy}) opacity={opacity}"
                );
            }
        }
    }
}

#[test]
fn extreme_and_degenerate_vectors_stay_bounded_and_keep_exact_coverage() {
    for (width, height) in [(1, 1), (29, 17), (93, 97)] {
        for (a, b, offset) in [
            ((-8192 * 256, -8192 * 256), (8192 * 256, 8192 * 256), (0, 0)),
            ((8192 * 256, -8192 * 256), (-8192 * 256, 8192 * 256), (0, 0)),
            ((-8192 * 256, 11), (-8192 * 256 + 127, 53 * 256), (8192, 0)),
            ((8192 * 256, 11), (8192 * 256 - 81, 53 * 256), (-8192, 0)),
            ((0, 0), (0, 0), (i32::MAX, i32::MIN)),
            ((0, 128), (64 * 256, 129), (0, 0)),
        ] {
            for stroke in [1, 255, 256, 257, 4096] {
                let mut a_pixels = vec![0x89abcdef; width * height + 11];
                let mut b_pixels = a_pixels.clone();
                for (p, reference) in [(&mut a_pixels, false), (&mut b_pixels, true)] {
                    let mut c = Canvas::new(p, width, height).unwrap();
                    c.offset_x = offset.0;
                    c.offset_y = offset.1;
                    c.opacity = 173;
                    if reference {
                        c.reference_stroke_line(a, b, stroke, 0xff123456, 255);
                        c.reference_stroke_circle(a.0, a.1, 4096 * 256, stroke, 0x89abcdef, 181);
                        c.reference_halo((a.0 / 256, a.1 / 256), 4096, 64, 0x67123456, 194);
                    } else {
                        c.stroke_line(a, b, stroke, 0xff123456, 255);
                        c.stroke_circle(a.0, a.1, 4096 * 256, stroke, 0x89abcdef, 181);
                        c.halo((a.0 / 256, a.1 / 256), 4096, 64, 0x67123456, 194);
                    }
                }
                assert_eq!(
                    a_pixels, b_pixels,
                    "a={a:?} b={b:?} offset={offset:?} stroke={stroke}"
                );
            }
        }
    }
}
