//! Pure decoder for absolute input reports. No MMIO or policy here. A complete
//! SYN_REPORT is required before delivering coordinates and button state.
use crate::{InputEvent, TouchPhase};
mod queue;
pub use queue::EventQueue;
mod power;
pub use power::PowerButton;

pub struct AbsolutePointer {
    min_x: i32,
    max_x: i32,
    min_y: i32,
    max_y: i32,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    seen_x: bool,
    seen_y: bool,
    down: bool,
    reported_down: bool,
    dirty: bool,
}
impl AbsolutePointer {
    pub fn new(x: (i32, i32), y: (i32, i32), size: (u32, u32)) -> Option<Self> {
        if x.0 >= x.1 || y.0 >= y.1 || size.0 == 0 || size.1 == 0 || size.0 > 8192 || size.1 > 8192
        {
            return None;
        }
        Some(Self {
            min_x: x.0,
            max_x: x.1,
            min_y: y.0,
            max_y: y.1,
            width: size.0,
            height: size.1,
            x: x.0,
            y: y.0,
            seen_x: false,
            seen_y: false,
            down: false,
            reported_down: false,
            dirty: false,
        })
    }
    fn reset(&mut self) -> InputEvent {
        self.down = false;
        self.reported_down = false;
        self.seen_x = false;
        self.seen_y = false;
        self.dirty = false;
        InputEvent::Touch {
            x: 0,
            y: 0,
            phase: TouchPhase::Cancel,
        }
    }
    pub fn feed(&mut self, kind: u16, code: u16, value: u32) -> Option<InputEvent> {
        match (kind, code) {
            (0, 3) => return Some(self.reset()),
            (3, 0) => {
                let x = value as i32;
                if !(self.min_x..=self.max_x).contains(&x) {
                    return Some(self.reset());
                }
                self.x = x;
                self.seen_x = true;
                self.dirty = true;
            }
            (3, 1) => {
                let y = value as i32;
                if !(self.min_y..=self.max_y).contains(&y) {
                    return Some(self.reset());
                }
                self.y = y;
                self.seen_y = true;
                self.dirty = true;
            }
            (1, 272) | (1, 330) => {
                if value <= 1 {
                    self.down = value == 1;
                    self.dirty = true;
                }
            }
            (0, 0) if self.dirty => {
                self.dirty = false;
                if !self.seen_x || !self.seen_y {
                    return None;
                }
                let phase = match (self.reported_down, self.down) {
                    (false, true) => TouchPhase::Down,
                    (true, false) => TouchPhase::Up,
                    (true, true) => TouchPhase::Move,
                    (false, false) => return None,
                };
                self.reported_down = self.down;
                let scale = |v: i32, min: i32, max: i32, extent: u32| {
                    ((i64::from(v) - i64::from(min)) as u64 * u64::from(extent - 1)
                        / (i64::from(max) - i64::from(min)) as u64) as u32
                };
                return Some(InputEvent::Touch {
                    x: scale(self.x, self.min_x, self.max_x, self.width),
                    y: scale(self.y, self.min_y, self.max_y, self.height),
                    phase,
                });
            }
            _ => {}
        }
        None
    }
}
pub mod keyboard;
