use crate::calibration::{Affine, Point};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
    Cancel,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub position: Point,
    pub phase: Phase,
}
#[derive(Default)]
pub struct Pointer {
    last: Option<Point>,
    blocked: bool,
}
impl Pointer {
    pub fn cancel(&mut self) -> Option<Event> {
        self.blocked = true;
        self.last.take().map(|position| Event {
            position,
            phase: Phase::Cancel,
        })
    }
    pub fn feed(
        &mut self,
        samples: &[Point],
        map: &Affine,
        width: u16,
        height: u16,
    ) -> Option<Event> {
        if samples.is_empty() {
            self.blocked = false;
            return self.last.take().map(|position| Event {
                position,
                phase: Phase::Up,
            });
        }
        if samples.len() != 1 {
            return self.cancel();
        }
        if self.blocked {
            return None;
        }
        let Some(position) = map.map(samples[0], width, height) else {
            return self.cancel();
        };
        let previous = self.last.replace(position);
        if previous == Some(position) {
            return None;
        }
        Some(Event {
            position,
            phase: if previous.is_some() {
                Phase::Move
            } else {
                Phase::Down
            },
        })
    }
}
