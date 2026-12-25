use crate::Rect;
/// Canonical input coordinates; the visible target is resolved by `back`.
pub const BACK: Rect = Rect::new(crate::WIDTH as i32 - 72, 70, 48, 48);
pub fn back(hand: gen_desktop::Handedness) -> Rect {
    super::navigation::back(super::navigation::SETUP_ROW, hand)
}
pub const INPUT: Rect = Rect::new(32, 244, 416, 56);
pub const SECRET_INPUT: Rect = Rect::new(32, 278, 416, 56);
const COMPACT_PC: bool = super::desktop::ENABLED && crate::HEIGHT < 720;
pub const PATTERN: Rect = if COMPACT_PC {
    Rect::new(100, 260, 280, 280)
} else {
    Rect::new(68, 280, 344, 344)
};
pub const PATTERN_CAPTION: Rect = if COMPACT_PC {
    Rect::new(32, 222, 416, 30)
} else {
    Rect::new(32, 236, 416, 30)
};
const PATTERN_STEP: i32 = if COMPACT_PC { 88 } else { 112 };
const PATTERN_INSET: i32 = if COMPACT_PC { 52 } else { 60 };
const PATTERN_TOP_INSET: i32 = if COMPACT_PC { 52 } else { 56 };
pub fn pattern_node(node: u8) -> (i32, i32) {
    (
        PATTERN.x + PATTERN_INSET + i32::from(node % 3) * PATTERN_STEP,
        PATTERN.y + PATTERN_TOP_INSET + i32::from(node / 3) * PATTERN_STEP,
    )
}
pub fn pattern_point(x: i32, y: i32) -> (i32, i32) {
    (
        x.saturating_sub(PATTERN.x + PATTERN_INSET)
            .saturating_mul(1024)
            / PATTERN_STEP,
        y.saturating_sub(PATTERN.y + PATTERN_TOP_INSET)
            .saturating_mul(1024)
            / PATTERN_STEP,
    )
}
pub fn method_row(i: usize) -> Rect {
    Rect::new(32, 236 + i as i32 * 112, 416, 100)
}
pub const RECOVER: Rect = Rect::new(32, 646, 336, 38);
pub const SESSION_END: Rect = Rect::new(32, 600, 416, 48);
pub const CLOCK_FORMAT: Rect = Rect::new(
    32,
    if COMPACT_PC {
        crate::HEIGHT as i32 - 180
    } else {
        550
    },
    416,
    48,
);
pub const KEYBOARD_SAMPLE: Rect = Rect::new(32, 368, 416, 50);
pub fn body_offset(progress: i32) -> i32 {
    ((crate::HEIGHT as i32 - 800) / 3).clamp(0, 96) * (1024 - progress.clamp(0, 1024)) / 1024
}
pub fn keyboard_row(i: usize) -> Rect {
    Rect::new(32, 224 + i as i32 * 74, 416, 64)
}
pub fn row(i: usize) -> Rect {
    Rect::new(32, 260 + i as i32 * 74, 416, 64)
}
pub fn welcome_option(index: usize) -> Rect {
    if super::desktop::ENABLED && crate::HEIGHT < 800 {
        Rect::new(32, next_at(0).y - 150 + index.min(1) as i32 * 74, 416, 64)
    } else {
        row(3 + index.min(1))
    }
}
pub fn welcome_hero() -> Rect {
    let size = if super::desktop::ENABLED && crate::HEIGHT < 800 {
        (welcome_option(0).y - 16 - 228).clamp(64, 220)
    } else {
        220
    };
    Rect::new(
        (480 - size) / 2,
        if super::desktop::ENABLED { 228 } else { 232 },
        size,
        size,
    )
}
pub fn zone_viewport(keyboard: bool) -> Rect {
    zone_viewport_at(if keyboard { 1024 } else { 0 })
}
pub fn zone_viewport_at(progress: i32) -> Rect {
    Rect::new(
        32,
        306,
        416,
        (next_at(progress).y - 318 - if COMPACT_PC { 68 } else { 0 }).clamp(92, 230),
    )
}
pub fn zone(i: usize, offset: i32) -> Rect {
    Rect::new(32, 306 + i as i32 * 46 - offset, 416, 44)
}
pub fn next(keyboard: bool) -> Rect {
    next_at(if keyboard { 1024 } else { 0 })
}
pub fn next_at(progress: i32) -> Rect {
    let bottom = crate::HEIGHT as i32 - 112;
    let raised = crate::keyboard::layout::PANEL.y - 68;
    Rect::new(
        374,
        bottom + (raised - bottom) * progress.clamp(0, 1024) / 1024,
        64,
        64,
    )
}
pub fn primary(progress: i32) -> Rect {
    let r = next_at(progress);
    Rect::new(32, r.y, 406, r.h)
}
pub fn pin(i: usize) -> Rect {
    if COMPACT_PC {
        return Rect::new(
            110 + (i % 3) as i32 * 100,
            284 + (i / 3) as i32 * 64,
            60,
            60,
        );
    }
    Rect::new(
        100 + (i % 3) as i32 * 100,
        320 + (i / 3) as i32 * 76,
        72,
        72,
    )
}
