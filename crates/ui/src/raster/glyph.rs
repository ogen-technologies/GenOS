//! Atlas glyph composition clipped once per glyph, without per-pixel dispatch.
use super::*;
impl Canvas<'_> {
    /// Immutable vector mask sharing the font atlas and the existing GPU leases.
    /// Geometry, tint and clipping are independent of the atlas density.
    pub(crate) fn vector_mask(
        &mut self,
        r: Rect,
        mask: &[u8],
        side: usize,
        glyph: usize,
        color: u32,
    ) {
        self.scaled_mask(r, mask, (side, side), glyph, color);
    }
    fn scaled_mask(
        &mut self,
        r: Rect,
        mask: &[u8],
        source: (usize, usize),
        glyph: usize,
        color: u32,
    ) {
        let (width, height) = source;
        if r.w <= 0
            || r.h <= 0
            || r.w > 256
            || r.h > 256
            || width == 0
            || height == 0
            || width > 256
            || height > 256
            || mask.len() != width * height
        {
            return;
        }
        if self.painter.is_some()
            && self.record(Draw {
                primitive: Primitive::Glyph,
                bounds: r,
                top: color,
                bottom: color,
                alpha: 255,
                image: ImageId::FONT,
                parameters: [glyph as i32, 0, 0, 0, 0, 0],
                ..Draw::default()
            })
        {
            return;
        }
        if r.w as usize == width && r.h as usize == height {
            self.glyph_mask(r, mask, color);
            return;
        }
        let left = i64::from(r.x) + i64::from(self.offset_x);
        let top = i64::from(r.y) + i64::from(self.offset_y);
        let (cx, cy, cr, cb) = self.clip_edges();
        let x0 = left.clamp(cx, cr) as usize;
        let x1 = (left + i64::from(r.w)).clamp(cx, cr) as usize;
        let y0 = top.clamp(cy, cb) as usize;
        let y1 = (top + i64::from(r.h)).clamp(cy, cb) as usize;
        let sample = |p: i64, extent: i32, side: usize| {
            let q = ((p * 2 + 1) * side as i64 * 128 / i64::from(extent) - 128)
                .clamp(0, (side as i64 - 1) * 256);
            let first = q as usize / 256;
            (first, (first + 1).min(side - 1), (q % 256) as u32)
        };
        let mut horizontal = [(0usize, 0usize, 0u32); 256];
        for (x, entry) in (x0..x1).zip(horizontal.iter_mut()) {
            *entry = sample(x as i64 - left, r.w, width);
        }
        for y in y0..y1 {
            let (a, b, fy) = sample(y as i64 - top, r.h, height);
            for (x, &(c, d, fx)) in (x0..x1).zip(&horizontal) {
                let first = u32::from(mask[a * width + c]) * (256 - fx)
                    + u32::from(mask[a * width + d]) * fx;
                let second = u32::from(mask[b * width + c]) * (256 - fx)
                    + u32::from(mask[b * width + d]) * fx;
                let alpha = ((first * (256 - fy) + second * fy + 32768) / 65536)
                    * u32::from(self.opacity)
                    / 255;
                let pixel = &mut self.pixels[y * self.width + x];
                *pixel = blend(*pixel, color, alpha as u8);
            }
        }
    }
    pub(crate) fn vector_pixels(
        &mut self,
        r: Rect,
        bytes: &[u8],
        tile: gen_vector::atlas::Rect,
        image: ImageId,
    ) {
        use gen_vector::atlas::{HEIGHT, WIDTH};
        let source = Rect::new(
            i32::from(tile.x),
            i32::from(tile.y),
            i32::from(tile.width),
            i32::from(tile.height),
        );
        if bytes.len() != WIDTH * HEIGHT * 4
            || r.w != source.w
            || r.h != source.h
            || usize::from(tile.x) + usize::from(tile.width) > WIDTH
            || usize::from(tile.y) + usize::from(tile.height) > HEIGHT
        {
            return;
        }
        if self.painter.is_some()
            && self.record(Draw {
                primitive: Primitive::Layer,
                bounds: r,
                image,
                source,
                alpha: 255,
                ..Draw::default()
            })
        {
            return;
        }
        let left = i64::from(r.x) + i64::from(self.offset_x);
        let top = i64::from(r.y) + i64::from(self.offset_y);
        let (cx, cy, cr, cb) = self.clip_edges();
        let x0 = left.clamp(cx, cr) as usize;
        let x1 = (left + i64::from(r.w)).clamp(cx, cr) as usize;
        let y0 = top.clamp(cy, cb) as usize;
        let y1 = (top + i64::from(r.h)).clamp(cy, cb) as usize;
        for y in y0..y1 {
            for x in x0..x1 {
                let at = ((usize::from(tile.y) + (y as i64 - top) as usize) * WIDTH
                    + usize::from(tile.x)
                    + (x as i64 - left) as usize)
                    * 4;
                let src = gen_vector::raster::opacity(
                    u32::from_be_bytes(bytes[at..at + 4].try_into().expect("checked atlas")),
                    self.opacity,
                );
                let pixel = &mut self.pixels[y * self.width + x];
                let dst = ((*pixel & 0xffffff) << 8) | 255;
                *pixel = gen_vector::raster::over(dst, src) >> 8;
            }
        }
    }
    /// Uniform atlas scaling shared by CPU and GPU; no intermediate surface.
    pub fn text_scaled(&mut self, bounds: Rect, text: &str, font: Font, color: u32, scale: u16) {
        if self.opacity == 0 || bounds.w <= 0 || bounds.h <= 0 {
            return;
        }
        let scale = i32::from(scale.clamp(128, 1024));
        let width = i64::from(typography::width(text, font)) * i64::from(scale) / 1024;
        let x = i64::from(bounds.x) + (i64::from(bounds.w) - width) / 2;
        let y = i64::from(bounds.y)
            + (i64::from(bounds.h) - i64::from(font.height() * scale / 1024)) / 2;
        let mut cursor = 0i64;
        for ch in text.chars() {
            let glyph = typography::glyph_index(font, ch);
            let (at, w, h, left, top, advance) = typography::glyph_at(glyph);
            let gx = x + (cursor / 64 + i64::from(left)) * i64::from(scale) / 1024;
            let r = Rect::new(
                gx.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                (y + i64::from(top * scale / 1024)).clamp(i64::from(i32::MIN), i64::from(i32::MAX))
                    as i32,
                (w as i32 * scale / 1024).max(1),
                (h as i32 * scale / 1024).max(1),
            );
            self.scaled_mask(r, &typography::ALPHA[at..at + w * h], (w, h), glyph, color);
            cursor += i64::from(advance);
        }
    }
    pub fn text(&mut self, x: i32, y: i32, text: &str, font: Font, color: u32) {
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
            self.glyph_mask(
                Rect::new(gx, y.saturating_add(top), w as i32, h as i32),
                &typography::ALPHA[offset..offset + w * h],
                color,
            );
            cursor = cursor.saturating_add(i64::from(advance));
        }
    }

    fn glyph_mask(&mut self, r: Rect, mask: &[u8], color: u32) {
        if r.w == 0 || r.h == 0 {
            return;
        }
        let width = r.w as usize;
        // Preserve the existing saturating coordinate contract even if an
        // extreme translated origin makes several source pixels coincide.
        if r.x.checked_add(r.w).is_none() || r.y.checked_add(r.h).is_none() {
            for row in 0..r.h {
                for col in 0..r.w {
                    let alpha = mask[row as usize * width + col as usize];
                    if alpha != 0 {
                        self.pixel(
                            r.x.saturating_add(col),
                            r.y.saturating_add(row),
                            color,
                            alpha,
                        );
                    }
                }
            }
            return;
        }
        let left = i64::from(r.x) + i64::from(self.offset_x);
        let top = i64::from(r.y) + i64::from(self.offset_y);
        let (cx, cy, cr, cb) = self.clip_edges();
        let x0 = left.clamp(cx, cr) as usize;
        let x1 = (left + i64::from(r.w)).clamp(cx, cr) as usize;
        let y0 = top.clamp(cy, cb) as usize;
        let y1 = (top + i64::from(r.h)).clamp(cy, cb) as usize;
        if x0 == x1 || y0 == y1 {
            return;
        }
        let start_x = (x0 as i64 - left) as usize;
        for y in y0..y1 {
            let start = (y as i64 - top) as usize * width + start_x;
            let input = &mask[start..start + x1 - x0];
            let output = &mut self.pixels[y * self.width + x0..y * self.width + x1];
            if self.opacity == 255 {
                for (p, &alpha) in output.iter_mut().zip(input) {
                    *p = blend(*p, color, alpha);
                }
            } else {
                for (p, &alpha) in output.iter_mut().zip(input) {
                    *p = blend(
                        *p,
                        color,
                        (u16::from(alpha) * u16::from(self.opacity) / 255) as u8,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod scaling_tests {
    use super::*;
    #[test]
    fn rectangular_mask_clipping_matches_independent_bilinear_reference() {
        let mask: alloc::vec::Vec<u8> = (0..19 * 31).map(|i| (i * 37 % 256) as u8).collect();
        for r in [
            Rect::new(3, 4, 19, 31),
            Rect::new(-7, -3, 31, 48),
            Rect::new(20, 12, 9, 15),
        ] {
            for opacity in [0, 1, 127, 255] {
                let mut output = alloc::vec![0x102030;64*64];
                let mut c = Canvas::new(&mut output, 64, 64).unwrap();
                c.offset_x = 3;
                c.offset_y = 2;
                c.opacity = opacity;
                c.clip_content(Rect::new(5, 6, 40, 40));
                c.scaled_mask(r, &mask, (19, 31), 0, 0xabcdef);
                for y in 0..64 {
                    for x in 0..64 {
                        let local = (x - r.x - 3, y - r.y - 2);
                        let expected = if (8..48).contains(&x)
                            && (8..48).contains(&y)
                            && (0..r.w).contains(&local.0)
                            && (0..r.h).contains(&local.1)
                        {
                            let sx = (((i64::from(local.0) * 2 + 1) * 19 * 128 / i64::from(r.w))
                                - 128)
                                .clamp(0, 18 * 256);
                            let sy = (((i64::from(local.1) * 2 + 1) * 31 * 128 / i64::from(r.h))
                                - 128)
                                .clamp(0, 30 * 256);
                            let (a, b) = (sx as usize / 256, sy as usize / 256);
                            let (fx, fy) = (sx as u32 % 256, sy as u32 % 256);
                            let top = u32::from(mask[b * 19 + a]) * (256 - fx)
                                + u32::from(mask[b * 19 + (a + 1).min(18)]) * fx;
                            let bottom = u32::from(mask[(b + 1).min(30) * 19 + a]) * (256 - fx)
                                + u32::from(mask[(b + 1).min(30) * 19 + (a + 1).min(18)]) * fx;
                            let alpha = ((top * (256 - fy) + bottom * fy + 32768) / 65536)
                                * u32::from(opacity)
                                / 255;
                            blend(0x102030, 0xabcdef, alpha as u8)
                        } else {
                            0x102030
                        };
                        assert_eq!(
                            output[y as usize * 64 + x as usize],
                            expected,
                            "{r:?}, {opacity}, {x},{y}"
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn unscaled_text_preserves_atlas_pixels_and_extreme_positions_are_clipped() {
        let mut actual = alloc::vec![0;480*160];
        let mut expected = actual.clone();
        let bounds = Rect::new(0, 0, 480, 160);
        Canvas::new(&mut actual, 480, 160).unwrap().text_scaled(
            bounds,
            "11:59",
            Font::Clock,
            0xffffff,
            1024,
        );
        Canvas::new(&mut expected, 480, 160).unwrap().text(
            (480 - typography::width("11:59", Font::Clock)) / 2,
            (160 - Font::Clock.height()) / 2,
            "11:59",
            Font::Clock,
            0xffffff,
        );
        assert!(actual == expected);
        let mut c = Canvas::new(&mut actual, 480, 160).unwrap();
        for x in [i32::MIN, i32::MAX] {
            c.text_scaled(Rect::new(x, x, 48, 48), "00:00", Font::Clock, 0xffffff, 210);
        }
        assert!(actual == expected);
    }
}
