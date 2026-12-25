//! Shared wallet row geometry; draw, visibility and public hit targets agree.
use super::settings;
use crate::{Rect, Screen};

pub(crate) struct Rows {
    viewport: Rect,
    start: i32,
    count: usize,
}
impl Rows {
    pub fn new(viewport: Rect, origin: i32, screen: Screen, count: usize) -> Self {
        Self {
            viewport,
            start: origin + settings::static_height(screen) + settings::GROUP_HEIGHT,
            count,
        }
    }
    pub fn bounds(&self) -> Rect {
        Rect::new(
            self.viewport.x,
            self.start,
            self.viewport.w,
            self.count as i32 * settings::ROW_HEIGHT,
        )
    }
    pub fn row(&self, index: usize) -> Rect {
        Rect::new(
            self.viewport.x,
            self.start + index as i32 * settings::ROW_HEIGHT,
            self.viewport.w,
            settings::ROW_HEIGHT,
        )
    }
    pub fn visible(&self, shift: i32) -> core::ops::Range<usize> {
        let start = self.start + shift;
        let first = ((self.viewport.y - start).max(0) / settings::ROW_HEIGHT) as usize;
        let end = ((self.viewport.y + self.viewport.h - start).max(0) / settings::ROW_HEIGHT + 1)
            as usize;
        first.min(self.count)..end.min(self.count)
    }
}
