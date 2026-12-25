//! One responsive store/review geometry for drawing, pagination and input.
use super::{ListLayout, navigation};
use crate::Rect;
use gen_desktop::Handedness;
pub struct StoreLayout {
    pub panel: Rect,
    pub close: Rect,
    pub refresh: Rect,
    pub caption: Rect,
    pub title: Rect,
    pub previous: Rect,
    pub next: Rect,
    pub approve: Rect,
    pub install: Rect,
    pub rows: usize,
    pub row_top: i32,
    pub body_x: i32,
    pub body_width: i32,
    pub bundle_y: i32,
    pub platform_y: i32,
    pub publisher_y: i32,
    pub fingerprint_y: i32,
    pub permissions_y: i32,
    pub permissions: ListLayout,
    pub permission_columns: usize,
    pub hint_y: i32,
    pub footer_label_y: i32,
}
impl StoreLayout {
    pub fn new(width: i32, height: i32, hand: Handedness) -> Self {
        let desktop = width >= 800 || height < 800;
        let w = (width - 32).clamp(240, 640);
        let x = (width - w) / 2;
        let top = if desktop { 80 } else { 168 };
        let bottom = height - 22;
        let panel = Rect::new(x, top, w, (bottom - top).max(0));
        let header = Rect::new(x + 16, top + 16, w - 32, 44);
        let close = navigation::back(header, hand);
        let refresh = navigation::companion(header, hand);
        let caption = navigation::title(navigation::title(header, hand), hand);
        let title = Rect::new(x + 20, if desktop { top + 64 } else { 244 }, w - 40, 40);
        let row_top = if desktop { top + 132 } else { 280 };
        let footer = if desktop { height - 116 } else { height - 128 };
        let row_footer = height - 90;
        let rows = if desktop {
            ((row_footer - row_top - 8) / 58).clamp(1, 7) as usize
        } else {
            7
        };
        let body_x = x + 20;
        let body_width = w - 40;
        let (bundle_y, platform_y, publisher_y, fingerprint_y, permissions_y, permissions_top) =
            if desktop {
                (
                    top + 104,
                    top + 124,
                    top + 154,
                    top + 178,
                    top + 226,
                    top + 252,
                )
            } else {
                (293, 313, 350, 376, 432, 458)
            };
        let hint_y = if desktop { footer - 26 } else { height - 162 };
        Self {
            panel,
            close,
            refresh,
            caption,
            title,
            rows,
            row_top,
            body_x,
            body_width,
            previous: Rect::new(width / 2 - 124, row_footer, 48, 48),
            next: Rect::new(width / 2 + 76, row_footer, 48, 48),
            approve: Rect::new(width / 2 - 100, footer, 64, 64),
            install: Rect::new(width / 2 + 36, footer, 64, 64),
            bundle_y,
            platform_y,
            publisher_y,
            fingerprint_y,
            permissions_y,
            permissions: ListLayout {
                viewport: Rect::new(
                    body_x,
                    permissions_top,
                    body_width,
                    (hint_y - 10 - permissions_top).max(24),
                ),
                row_height: 24,
            },
            permission_columns: if desktop { 3 } else { 2 },
            hint_y,
            footer_label_y: footer + 75,
        }
    }
    pub fn row(&self, index: usize) -> Rect {
        Rect::new(
            self.body_x,
            self.row_top + index as i32 * 58,
            self.body_width,
            54,
        )
    }
    pub fn confirm_remove(&self) -> Rect {
        Rect::new(self.panel.x + self.panel.w / 2 - 32, self.install.y, 64, 64)
    }
    pub fn project_remove_choice(&self, erase_data: bool) -> Rect {
        let top = (self.bundle_y + 200).min(self.panel.y + self.panel.h - 170);
        Rect::new(
            self.body_x,
            top + if erase_data { 76 } else { 0 },
            self.body_width,
            64,
        )
    }
}
