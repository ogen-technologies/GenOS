//! Board reference, not a calibrated fuel gauge. From the privately saved
//! /battery battery0_profile_t2 (SHA256 1f3d99f8d2d660cf80610102b752c6ff98381f20ea5c10ec83ad3925215a98f4).
//! Normalize its discharge index, not its unverified nominal capacity. All
//! temperature tables are identical: expose estimated quality to the UI.
use gen_system::battery::{Curve, Point};
const POINTS: [Point; 11] = [
    Point {
        millivolts: 4187,
        percent: 100,
    },
    Point {
        millivolts: 4040,
        percent: 90,
    },
    Point {
        millivolts: 4033,
        percent: 80,
    },
    Point {
        millivolts: 4020,
        percent: 69,
    },
    Point {
        millivolts: 3903,
        percent: 58,
    },
    Point {
        millivolts: 3872,
        percent: 49,
    },
    Point {
        millivolts: 3845,
        percent: 39,
    },
    Point {
        millivolts: 3784,
        percent: 28,
    },
    Point {
        millivolts: 3642,
        percent: 18,
    },
    Point {
        millivolts: 3532,
        percent: 9,
    },
    Point {
        millivolts: 3420,
        percent: 0,
    },
];
pub fn curve() -> Curve<'static> {
    Curve::new(&POINTS).expect("bounded reference curve")
}
