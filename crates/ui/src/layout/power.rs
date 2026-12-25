use super::desktop::form;
use crate::Rect;
pub const BODY_OFFSET_Y: i32 = if super::desktop::ENABLED {
    (crate::HEIGHT as i32 - 720) / 2
} else {
    0
};
pub const fn body(rect: Rect) -> Rect {
    let r = form(rect);
    Rect::new(r.x, r.y + BODY_OFFSET_Y, r.w, r.h)
}
pub const LOCK: Rect = Rect::new(332, 82, 48, 48);
pub const MENU: Rect = Rect::new(396, 82, 48, 48);
pub const LOCK_SCREEN: Rect = Rect::new(crate::WIDTH as i32 - 68, 4, 48, 48);
pub const SETUP: Rect = LOCK_SCREEN;
pub fn cover_trigger(hand: gen_desktop::Handedness) -> Rect {
    Rect::new(
        hand.x(LOCK_SCREEN.x, LOCK_SCREEN.w, crate::WIDTH as i32),
        LOCK_SCREEN.y,
        LOCK_SCREEN.w,
        LOCK_SCREEN.h,
    )
}
pub const SHUTDOWN: Rect = body(Rect::new(116, 272, 80, 80));
pub const RESTART: Rect = body(Rect::new(284, 272, 80, 80));
pub const SLEEP: Rect = body(Rect::new(208, 410, 64, 64));
pub const CONFIRM: Rect = body(Rect::new(200, 370, 80, 80));
pub const CANCEL: Rect = form(Rect::new(212, crate::HEIGHT as i32 - 100, 56, 56));
pub fn offset(progress: u32) -> i32 {
    (1024 - progress.min(1024)) as i32 * 20 / 1024
}
