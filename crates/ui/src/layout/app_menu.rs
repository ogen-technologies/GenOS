//! A bounded contextual surface beside its source icon, shared by paint and hit.
use crate::{HEIGHT, Rect, WIDTH};
pub const WIDTH_MENU: i32 = 304;
pub const HEADER: i32 = 56;
pub const ROW: i32 = 56;
#[derive(Clone, Copy, Debug)]
pub struct MenuLayout {
    pub icon: Rect,
    pub panel: Rect,
    pub below: bool,
    pub count: usize,
}
impl MenuLayout {
    pub fn new(source: Rect, count: usize) -> Self {
        let size = source.w.min(source.h).clamp(48, 96);
        let icon = Rect::new(
            source.x.clamp(16, WIDTH as i32 - size - 16),
            source.y.clamp(80, HEIGHT as i32 - size - 20),
            size,
            size,
        );
        let count = count.min(6);
        let height = HEADER + ROW * count as i32 + 8;
        let below = icon.y + icon.h + 12 + height <= HEIGHT as i32 - 28;
        let y = if below {
            icon.y + icon.h + 12
        } else {
            icon.y - height - 12
        };
        let x = if icon.x + icon.w / 2 < WIDTH as i32 / 2 {
            icon.x
        } else {
            icon.x + icon.w - WIDTH_MENU
        };
        let panel = Rect::new(
            x.clamp(16, WIDTH as i32 - WIDTH_MENU - 16),
            y.clamp(80, HEIGHT as i32 - height - 28),
            WIDTH_MENU,
            height,
        );
        Self {
            icon,
            panel,
            below,
            count,
        }
    }
    pub fn row(self, index: usize) -> Option<Rect> {
        (index < self.count).then(|| {
            Rect::new(
                self.panel.x + 8,
                self.panel.y + HEADER + index as i32 * ROW,
                self.panel.w - 16,
                ROW,
            )
        })
    }
    pub fn close(self) -> Rect {
        Rect::new(self.panel.x + self.panel.w - 50, self.panel.y + 6, 44, 44)
    }
    pub fn row_at(self, x: i32, y: i32) -> Option<usize> {
        (0..self.count).find(|i| self.row(*i).is_some_and(|r| r.contains(x, y)))
    }
}
