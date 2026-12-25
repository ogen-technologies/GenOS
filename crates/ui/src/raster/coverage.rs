//! Integer pixel-centre intervals; no antialiasing is applied here. Callers
//! retain their original coverage formula at every boundary pixel.
use super::sqrt;
use core::ops::Range;

/// Inclusive circle in Q8, intersected with an already validated scanline.
/// Empty/offscreen coordinates are clipped before conversion to usize.
pub(super) fn circle_span(cx: i64, dy: i64, radius: i64, clip: Range<usize>) -> Range<usize> {
    if radius <= 0 || dy.unsigned_abs() > radius as u64 {
        return clip.start..clip.start;
    }
    let extent = i64::from(sqrt((radius * radius - dy * dy) as u64));
    let start = (cx - extent - 128 + 255)
        .div_euclid(256)
        .clamp(clip.start as i64, clip.end as i64) as usize;
    let end =
        ((cx + extent - 128).div_euclid(256) + 1).clamp(start as i64, clip.end as i64) as usize;
    start..end
}
