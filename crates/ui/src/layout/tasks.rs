//! Shared navigation safe area and native-window lift geometry in logical units.
use crate::{HEIGHT, Rect};
/// Forgiving gesture start, independent of the thin visual indicator.
pub const EDGE: Rect = Rect::new(0, HEIGHT as i32 - 44, crate::WIDTH as i32, 44);
/// Only this strip owns taps. Above it, recognize an upward drag first so
/// keyboard keys and bottom application controls keep their normal targets.
pub const EDGE_EXCLUSIVE: Rect = Rect::new(0, HEIGHT as i32 - 20, crate::WIDTH as i32, 20);
pub const INDICATOR: Rect = Rect::new((crate::WIDTH as i32 - 134) / 2, HEIGHT as i32 - 9, 134, 5);
pub const WINDOW: Rect = super::CANVAS;
const LIFT_AREA_HEIGHT: i32 = HEIGHT as i32 - 260;
const FIT_WIDTH: i32 = (LIFT_AREA_HEIGHT - 32) * WINDOW.w / WINDOW.h;
const LIFT_WIDTH: i32 = if FIT_WIDTH < 304 { FIT_WIDTH } else { 304 };
const LIFT_HEIGHT: i32 = WINDOW.h * LIFT_WIDTH / WINDOW.w;
/// The direct finger-following window shape. Release continues to its owned
/// launch origin; this rectangle is not an independent navigation destination.
pub const EXIT_PREVIEW: Rect = Rect::new(
    (WINDOW.w - LIFT_WIDTH) / 2,
    152 + (LIFT_AREA_HEIGHT - 32 - LIFT_HEIGHT) / 2,
    LIFT_WIDTH,
    LIFT_HEIGHT,
);
