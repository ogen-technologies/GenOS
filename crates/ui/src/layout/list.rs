//! Shared list geometry, independent of input, data ownership and rendering.
use crate::Rect;

#[derive(Clone, Copy)]
pub struct ListLayout {
    pub viewport: Rect,
    pub row_height: i32,
}
impl ListLayout {
    pub const NOTIFICATIONS: Self = Self {
        viewport: Rect::new(28, 252, 424, super::bottom(766) - 252),
        row_height: 88,
    };
    pub const PANEL: Self = Self {
        viewport: Rect::new(28, 292, 424, super::bottom(766) - 292),
        row_height: 64,
    };
    pub const ACTIVITY: Self = Self {
        viewport: Rect::new(24, 282, 432, super::bottom(778) - 282),
        row_height: 72,
    };
    pub fn max(self, count: usize) -> i32 {
        (count.min(1024) as i32 * self.row_height - self.viewport.h).max(0)
    }
    pub fn row(self, index: usize, offset: i32) -> Rect {
        Rect::new(
            self.viewport.x,
            self.viewport.y + index as i32 * self.row_height - offset,
            self.viewport.w,
            self.row_height,
        )
    }
    pub fn visible(self, count: usize, offset: i32) -> core::ops::Range<usize> {
        let offset = offset.clamp(0, self.max(count));
        let first = (offset / self.row_height) as usize;
        let end = ((offset + self.viewport.h) as usize).div_ceil(self.row_height as usize);
        first.min(count)..end.min(count)
    }
    pub fn index(self, count: usize, offset: i32, x: i32, y: i32) -> Option<usize> {
        if !self.viewport.contains(x, y) {
            return None;
        }
        let i =
            ((y - self.viewport.y + offset.clamp(0, self.max(count))) / self.row_height) as usize;
        (i < count).then_some(i)
    }
}
