//! Public, fixed-capacity invalidation. Overflow requests complete composition;
//! it never discards a changed rectangle or retains private source pixels.
use crate::Rect;
pub const CAPACITY: usize = 16;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DamageSet {
    rects: [Rect; CAPACITY],
    len: u8,
    full: bool,
}
impl Default for DamageSet {
    fn default() -> Self {
        Self::empty()
    }
}
impl DamageSet {
    pub const CAPACITY: usize = CAPACITY;
    pub const fn empty() -> Self {
        Self {
            rects: [Rect::new(0, 0, 0, 0); CAPACITY],
            len: 0,
            full: false,
        }
    }
    pub const fn full() -> Self {
        Self {
            full: true,
            ..Self::empty()
        }
    }
    pub const fn is_full(self) -> bool {
        self.full
    }
    pub fn is_empty(self) -> bool {
        !self.full && self.len == 0
    }
    pub fn regions(&self) -> &[Rect] {
        &self.rects[..usize::from(self.len)]
    }
    pub fn add(&mut self, rect: Rect) {
        if self.full {
            return;
        }
        let r = rect.intersection(crate::layout::CANVAS);
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        if self.regions().iter().any(|old| {
            old.x <= r.x && old.y <= r.y && old.x + old.w >= r.x + r.w && old.y + old.h >= r.y + r.h
        }) {
            return;
        }
        if usize::from(self.len) == CAPACITY {
            *self = Self::full();
            return;
        }
        self.rects[usize::from(self.len)] = r;
        self.len += 1;
    }
    pub fn bounds(&self) -> Option<Rect> {
        if self.full {
            return None;
        }
        self.regions().iter().copied().reduce(|a, b| {
            let (x, y) = (a.x.min(b.x), a.y.min(b.y));
            Rect::new(
                x,
                y,
                (a.x + a.w).max(b.x + b.w) - x,
                (a.y + a.h).max(b.y + b.h) - y,
            )
        })
    }
}

/// Refine a rendered logical region against the synchronous presenter's last
/// image. Equal rows require one ordinary RAM comparison. Only changed spans
/// update the retained image. Adjacent spans of equal width share one region.
pub(crate) fn update_scanout(
    previous: &mut [u32],
    current: &[u32],
    area: Rect,
    changed: &mut DamageSet,
) {
    let area = area.intersection(crate::layout::CANVAS);
    if area.w <= 0 || area.h <= 0 {
        return;
    }
    let x = area.x as usize;
    let width = area.w as usize;
    let mut run: Option<Rect> = None;
    // At most CAPACITY bands for a full reconstruction, also when the contents
    // change on every row. The original full fallback remains exact on overflow.
    let band_height = crate::HEIGHT.div_ceil(CAPACITY);
    let bottom = (area.y + area.h) as usize;
    for top in (area.y as usize..bottom).step_by(band_height) {
        let mut left = width;
        let mut right = 0;
        let mut first_y = bottom;
        let mut end_y = top;
        for y in top..(top + band_height).min(bottom) {
            let start = y * crate::WIDTH + x;
            let old = &mut previous[start..start + width];
            let new = &current[start..start + width];
            if old == new {
                continue;
            }
            // Bound the fringe to 31 extra pixels on each side. Comparing
            // blocks lets the native memory routine skip long unchanged runs.
            let first = old
                .chunks(32)
                .zip(new.chunks(32))
                .take_while(|(a, b)| a == b)
                .count()
                * 32;
            let tail = old[first..]
                .rchunks_exact(32)
                .zip(new[first..].rchunks_exact(32))
                .take_while(|(a, b)| a == b)
                .count()
                * 32;
            let end = width - tail;
            old[first..end].copy_from_slice(&new[first..end]);
            left = left.min(first);
            right = right.max(end);
            first_y = first_y.min(y);
            end_y = y + 1;
        }
        if right > left {
            let next = Rect::new(
                (x + left) as i32,
                first_y as i32,
                (right - left) as i32,
                (end_y - first_y) as i32,
            );
            if let Some(r) = &mut run
                && r.x == next.x
                && r.w == next.w
                && r.y + r.h == next.y
            {
                r.h += next.h;
            } else {
                if let Some(r) = run {
                    changed.add(r);
                }
                run = Some(next);
            }
        }
    }
    if let Some(r) = run {
        changed.add(r);
    }
}
