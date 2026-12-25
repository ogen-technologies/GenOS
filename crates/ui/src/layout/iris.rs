//! One reversible iris path for every launcher level. Q10 progress, Q14 trig;
//! no floating point, allocation, per-frame cache or rotating icon textures.
use super::{CENTER, Rect};

const ONE: i32 = 1024;
const TRIG_ONE: i32 = 16384;
// Quarter sine, every 1/16 of a right angle; interpolation stays subpixel at
// the launcher's 138-unit radius, unlike the former small-angle polynomial.
const SINE: [i32; 17] = [
    0, 1606, 3196, 4756, 6270, 7723, 9102, 10394, 11585, 12665, 13623, 14449, 15137, 15679, 16069,
    16305, 16384,
];

fn sine(phase: i32) -> i32 {
    let index = (phase / 64) as usize;
    if index == 16 {
        return TRIG_ONE;
    }
    SINE[index] + ((SINE[index + 1] - SINE[index]) * (phase % 64) + 32) / 64
}

pub(super) fn place(target: Rect, progress: i32) -> Rect {
    let p = progress.clamp(0, ONE);
    let (cx, cy) = (CENTER.x + CENTER.w / 2, CENTER.y + CENTER.h / 2);
    let (dx, dy) = (target.x + target.w / 2 - cx, target.y + target.h / 2 - cy);
    // Keep rotation visible after the icons have emerged from the centre.
    // Opening: -90° → 0° clockwise; folding retraces the very same curve.
    let angle = ONE - p * p / ONE;
    let (sin, cos) = (sine(angle), sine(ONE - angle));
    let scale = |value: i32| (i64::from(value) * i64::from(p) / i64::from(TRIG_ONE * ONE)) as i32;
    Rect::new(
        cx + scale(dx * cos + dy * sin) - target.w / 2,
        cy + scale(-dx * sin + dy * cos) - target.h / 2,
        target.w,
        target.h,
    )
}
