//! Design-system navigation anchors shared by painting and pointer hit testing.
//! Back is the outermost action at the top of its view: right for a right-handed
//! layout, left for a left-handed one. Text and directional glyphs stay readable.
use crate::Rect;
use gen_desktop::Handedness;

pub const PAGE_ROW: Rect = Rect::new(24, 78, crate::WIDTH as i32 - 48, 48);
pub fn page_row(screen: crate::Screen) -> Rect {
    if super::desktop::ENABLED && screen.is_settings() {
        super::desktop::body(78, 48)
    } else {
        PAGE_ROW
    }
}
pub const SETUP_ROW: Rect = Rect::new(24, 70, crate::WIDTH as i32 - 48, 48);
pub const GAP: i32 = 12;

pub fn back(row: Rect, hand: Handedness) -> Rect {
    let size = row.h.min(48);
    Rect::new(
        if hand.mirrored() {
            row.x
        } else {
            row.x + row.w - size
        },
        row.y,
        size,
        size,
    )
}

/// The remaining title area keeps its ordinary reading order in both modes.
pub fn title(row: Rect, hand: Handedness) -> Rect {
    let action = back(row, hand);
    Rect::new(
        row.x + if hand.mirrored() { action.w + GAP } else { 0 },
        row.y,
        (row.w - action.w - GAP).max(0),
        row.h,
    )
}

/// A secondary action stays inward of Back, never between Back and the edge.
pub fn companion(row: Rect, hand: Handedness) -> Rect {
    let action = back(row, hand);
    Rect::new(
        action.x
            + if hand.mirrored() {
                action.w + GAP
            } else {
                -action.w - GAP
            },
        action.y,
        action.w,
        action.h,
    )
}
