//! Shared integer orbital geometry for setup and authentication feedback.
use crate::Canvas;
use core::ops::Range;
include!("orbit_points.rs");

pub(crate) fn point(center: (i32, i32), radius: i32, tick: i32) -> (i32, i32) {
    let (x, y) = POINTS[tick.rem_euclid(100) as usize];
    (center.0 + x * radius / 1000, center.1 + y * radius / 1000)
}
pub(crate) fn point_q8(center: (i32, i32), radius: i32, tick: i32) -> (i32, i32) {
    let (x, y) = POINTS[tick.rem_euclid(100) as usize];
    (
        center.0 * 256 + x * radius * 256 / 1000,
        center.1 * 256 + y * radius * 256 / 1000,
    )
}
pub(crate) fn arc(
    c: &mut Canvas<'_>,
    orbit: (i32, i32, i32),
    ticks: Range<i32>,
    color: u32,
    alpha: u8,
) {
    if ticks.end - ticks.start >= 100 {
        c.stroke_circle(
            orbit.0 * 256,
            orbit.1 * 256,
            orbit.2 * 256,
            256,
            color,
            alpha,
        );
        return;
    }
    for i in ticks.take(100) {
        let a = point_q8((orbit.0, orbit.1), orbit.2, i);
        let b = point_q8((orbit.0, orbit.1), orbit.2, i + 1);
        c.stroke_line(a, b, 320, color, alpha);
    }
}
