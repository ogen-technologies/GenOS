//! Shared clipped rounded coverage, evaluated once per scanline.
use super::{Rect, sqrt};
// Exact Q8 contours for the common radii. The triangular immutable table
// shares top/bottom and left/right symmetry: 8,320 bytes, no runtime warming.
const CACHED_RADIUS: usize = 64;
const CONTOUR_COUNT: usize = CACHED_RADIUS * (CACHED_RADIUS + 1) / 2;
static CONTOURS: [u32; CONTOUR_COUNT] = contours();
const fn contours() -> [u32; CONTOUR_COUNT] {
    let mut out = [0; CONTOUR_COUNT];
    let mut radius = 1;
    while radius <= CACHED_RADIUS {
        let mut row = 0;
        let rr = radius as u64 * 256;
        while row < radius {
            let dy = rr - (row as u64 * 256 + 128);
            out[radius * (radius - 1) / 2 + row] = rr as u32 - sqrt(rr * rr - dy * dy);
            row += 1;
        }
        radius += 1;
    }
    out
}

pub(super) fn corner_inset(radius: i64, row: i64) -> i64 {
    if row >= radius {
        return 0;
    }
    if radius <= CACHED_RADIUS as i64 {
        return i64::from(CONTOURS[(radius * (radius - 1) / 2 + row) as usize]);
    }
    let rr = radius * 256;
    let dy = rr - (row * 256 + 128);
    rr - i64::from(sqrt((rr * rr - dy * dy).max(0) as u64))
}
pub(super) struct Rows {
    rect: Rect,
    radius: i64,
    top: i64,
    left: i64,
    y: usize,
    end: usize,
    clip: Rect,
}
#[derive(Clone, Copy)]
pub(super) struct Row {
    pub y: usize,
    pub left: i64,
    pub right: i64,
    pub x0: usize,
    pub x1: usize,
}
impl Row {
    pub fn whole(self) -> core::ops::Range<usize> {
        let first = (self.left + 255)
            .div_euclid(256)
            .clamp(self.x0 as i64, self.x1 as i64) as usize;
        let end = self
            .right
            .div_euclid(256)
            .clamp(first as i64, self.x1 as i64) as usize;
        first..end
    }
    pub fn coverage(self, x: usize) -> u32 {
        ((x as i64 * 256 + 256).min(self.right) - (x as i64 * 256).max(self.left)).clamp(0, 256)
            as u32
    }
}
impl Rows {
    pub fn new(rect: Rect, radius: i32, offset: (i32, i32), clip: Rect) -> Self {
        let top = i64::from(rect.y) + i64::from(offset.1);
        let left = i64::from(rect.x) + i64::from(offset.0);
        let visible = rect.w > 0
            && clip.w > 0
            && left < i64::from(clip.x + clip.w)
            && left + i64::from(rect.w) > i64::from(clip.x);
        let y = top.clamp(i64::from(clip.y), i64::from(clip.y + clip.h)) as usize;
        let end = (top + i64::from(rect.h.max(0)))
            .clamp(i64::from(clip.y), i64::from(clip.y + clip.h)) as usize;
        Self {
            rect,
            radius: i64::from(radius.clamp(0, rect.w.min(rect.h).max(0) / 2).min(4096)),
            top,
            left,
            y,
            end: if visible { end } else { y },
            clip,
        }
    }
}

impl Iterator for Rows {
    type Item = Row;
    fn next(&mut self) -> Option<Row> {
        if self.y >= self.end {
            return None;
        }
        let y = self.y;
        self.y += 1;
        let row = y as i64 - self.top;
        let inset = corner_inset(self.radius, row.min(i64::from(self.rect.h) - 1 - row));
        let left = self.left * 256 + inset;
        let right = (self.left + i64::from(self.rect.w)) * 256 - inset;
        let lo = i64::from(self.clip.x);
        let hi = i64::from(self.clip.x + self.clip.w);
        Some(Row {
            y,
            left,
            right,
            x0: left.div_euclid(256).clamp(lo, hi) as usize,
            x1: (right + 255).div_euclid(256).clamp(lo, hi) as usize,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cached_contours_and_large_radius_fallback_match_the_original_scanline_equation() {
        for radius in (0..=65).chain([127, 128, 511, 4096]) {
            for height in [radius * 2, radius * 2 + 1, radius * 2 + 19] {
                for row in 0..height {
                    let rr = radius * 256;
                    let dy = (rr - (row * 256 + 128))
                        .max(row * 256 + 128 - (height - radius) * 256)
                        .max(0);
                    let expected = if dy > 0 {
                        rr - i64::from(sqrt((rr * rr - dy * dy).max(0) as u64))
                    } else {
                        0
                    };
                    assert_eq!(corner_inset(radius, row.min(height - 1 - row)), expected);
                }
            }
        }
    }
    #[test]
    fn invisible_shapes_do_not_evaluate_scanlines_but_one_pixel_slivers_remain() {
        let clip = Rect::new(3, 5, 37, 41);
        for (r, offset) in [
            (Rect::new(40, 5, 100, 80), (0, 0)),
            (Rect::new(-27, 5, 30, 80), (0, 0)),
            (Rect::new(2, 5, 10, 80), (38, 0)),
            (Rect::new(2, 5, 10, 80), (i32::MIN, 0)),
        ] {
            assert!(Rows::new(r, 12, offset, clip).next().is_none());
        }
        assert!(
            Rows::new(
                Rect::new(0, 0, 100, 100),
                12,
                (0, 0),
                Rect::new(20, 5, 0, 41)
            )
            .next()
            .is_none()
        );
        for r in [Rect::new(39, 5, 30, 41), Rect::new(-26, 5, 30, 41)] {
            let row = Rows::new(r, 0, (0, 0), clip).next().unwrap();
            assert_eq!(row.x1 - row.x0, 1);
        }
        let row = Rows::new(Rect::new(i32::MAX, 5, 30, 41), 0, (i32::MIN, 0), clip)
            .next()
            .unwrap();
        assert_eq!(row.x0, 3);
        assert_eq!(row.x1, 29);
    }
}
