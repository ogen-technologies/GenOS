//! Bounded circular frame, shared by prepared SVGs and the fallback emblem.
use crate::{Canvas, Rect};

pub(super) const MAX_SIZE: i32 = 256;

#[derive(Clone, Copy)]
pub(super) struct Geometry {
    pub x: i32,
    pub y: i32,
    pub size: i32,
}
impl Geometry {
    pub fn new(r: Rect) -> Option<Self> {
        let size = r.w.min(r.h);
        if !(12..=MAX_SIZE).contains(&size)
            || r.w > 4096
            || r.h > 4096
            || [r.x, r.y].iter().any(|v| !(-4096..=4096).contains(v))
        {
            return None;
        }
        Some(Self {
            x: r.x + (r.w - size) / 2,
            y: r.y + (r.h - size) / 2,
            size,
        })
    }
    pub fn inset(self, amount: i32) -> Self {
        Self {
            x: self.x + amount,
            y: self.y + amount,
            size: self.size - amount * 2,
        }
    }
    fn rect(self, r: (i32, i32, i32, i32)) -> Rect {
        let scale = |v: i32| (v * self.size + 32) / 64;
        Rect::new(
            self.x + scale(r.0),
            self.y + scale(r.1),
            (scale(r.0 + r.2) - scale(r.0)).max(1),
            (scale(r.1 + r.3) - scale(r.1)).max(1),
        )
    }
    pub fn fill(
        self,
        c: &mut Canvas<'_>,
        bounds: (i32, i32, i32, i32),
        radius: i32,
        color: u32,
        alpha: u8,
    ) {
        c.round_rect(
            self.rect(bounds),
            ((radius * self.size + 32) / 64).max(1),
            color,
            alpha,
        );
    }
}
