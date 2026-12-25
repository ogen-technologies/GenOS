//! Shared protected-input geometry, with room reserved for the native keyboard.
use crate::Rect;
pub struct Layout {
    pub panel: Rect,
    pub title: Rect,
    pub back: Rect,
    pub source: Rect,
    pub destination: Rect,
    pub username: Rect,
    pub secret: Rect,
    pub notice: Rect,
    pub save: Rect,
    pub delete: Rect,
}
pub fn layout(hand: gen_desktop::Handedness, keyboard: bool) -> Layout {
    let width = (crate::WIDTH as i32 - 32).min(600);
    let bottom = if keyboard {
        crate::keyboard::layout::PANEL.y - 8
    } else {
        crate::HEIGHT as i32 - 24
    };
    let top = super::HEADER_HEIGHT + 12;
    let panel = Rect::new(
        (crate::WIDTH as i32 - width) / 2,
        top,
        width,
        (bottom - top).min(628),
    );
    let row = Rect::new(panel.x + 16, panel.y + 12, panel.w - 32, 48);
    let back = super::navigation::back(row, hand);
    let title = super::navigation::title(row, hand);
    let x = panel.x + 24;
    let w = panel.w - 48;
    let source = Rect::new(x, panel.y + 64, w, 26);
    let destination = Rect::new(x, panel.y + 98, w, 72);
    let username = Rect::new(x, panel.y + 174, w, 52);
    let secret = Rect::new(x, panel.y + 236, w, 52);
    let save = Rect::new(x, panel.y + panel.h - 58, w, 42);
    let delete = Rect::new(x, panel.y + panel.h - 102, w, 36);
    let notice = Rect::new(
        x,
        secret.y + secret.h + 14,
        w,
        ((if keyboard { save.y } else { delete.y }) - secret.y - secret.h - 22).max(0),
    );
    Layout {
        panel,
        title,
        back,
        source,
        destination,
        username,
        secret,
        notice,
        save,
        delete,
    }
}
