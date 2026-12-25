//! Header-anchored control shade. Its extent follows the pointer, then settles
//! from exactly that extent. Both directions may recapture a settling shade.
use crate::{HEIGHT, layout::HEADER_HEIGHT, theme::TRANSITION_MS};

pub const EXTENT: i32 = HEIGHT as i32 - HEADER_HEIGHT;

#[derive(Clone, Copy)]
struct Pull {
    origin_y: i32,
    origin_extent: i32,
    extent: i32,
    return_open: bool,
    motion: super::motion::History,
}

pub(super) struct Shade {
    from: i32,
    target: i32,
    start: u64,
    until: u64,
    pull: Option<Pull>,
}
impl Shade {
    pub const fn new() -> Self {
        Self {
            from: 0,
            target: 0,
            start: 0,
            until: 0,
            pull: None,
        }
    }
    pub fn extent(&self, now: u64) -> i32 {
        if let Some(pull) = self.pull {
            return pull.extent;
        }
        if now >= self.until {
            return self.target;
        }
        let t = now.saturating_sub(self.start).min(TRANSITION_MS) * 1024 / TRANSITION_MS;
        let eased = 1024 - (1024 - t).pow(3) / (1024 * 1024);
        self.from + (self.target - self.from) * eased as i32 / 1024
    }
    pub fn animating(&self, now: u64) -> bool {
        self.pull.is_none() && now < self.until
    }
    pub fn final_frame(&self, now: u64, last: u64) -> bool {
        self.pull.is_none() && self.until > last && now >= self.until
    }
    pub fn tracking(&self) -> bool {
        self.pull.is_some()
    }
    pub fn opened(&self) -> bool {
        self.target == EXTENT
    }
    pub fn settle(&mut self, open: bool, now: u64, reduced_motion: bool) {
        self.from = self.extent(now);
        self.target = if open { EXTENT } else { 0 };
        self.pull = None;
        self.start = now;
        self.until = if reduced_motion || self.from == self.target {
            now
        } else {
            now.saturating_add(TRANSITION_MS)
        };
    }
    /// Capture the displayed extent before a route change mutates its target.
    /// Cancellation restores the previous endpoint, not a direction guessed
    /// from the latest movement. This also handles reversal while settling.
    pub fn begin_from(&mut self, origin_y: i32, extent: i32, return_open: bool, began: u64) {
        let extent = extent.clamp(0, EXTENT);
        self.pull = Some(Pull {
            origin_y,
            origin_extent: extent,
            extent,
            return_open,
            motion: super::motion::History::new(origin_y, began),
        });
    }
    pub fn track(&mut self, y: i32, now: u64) {
        if let Some(pull) = &mut self.pull {
            pull.motion.observe(y, now);
            pull.extent = pull
                .origin_extent
                .saturating_add(y.saturating_sub(pull.origin_y))
                .clamp(0, EXTENT);
        }
    }
    pub fn release(&mut self, observed: u64, now: u64, reduced_motion: bool, cancel: bool) {
        let Some(pull) = self.pull else { return };
        let delta = pull.extent - pull.origin_extent;
        let speed = pull.motion.velocity(observed, 3000);
        let flick = delta.abs() >= 28 && speed.abs() >= 650 && speed.signum() == delta.signum();
        let open = if cancel {
            pull.return_open
        } else if flick {
            delta > 0
        } else if delta >= 60 {
            true
        } else if delta <= -65 {
            false
        } else {
            pull.return_open
        };
        self.settle(open, now, reduced_motion);
    }
    /// External state invalidation cancels the gesture at its original endpoint.
    pub fn reset_pull(&mut self) {
        if let Some(pull) = self.pull.take() {
            self.target = if pull.return_open { EXTENT } else { 0 };
            self.from = self.target;
            self.until = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recapture_and_cancel_keep_the_visible_extent_before_settling() {
        let mut shade = Shade::new();
        shade.settle(true, 0, false);
        let visible = shade.extent(80);
        assert!(visible > 0 && visible < EXTENT);
        shade.begin_from(200, visible, true, 80);
        assert_eq!(shade.extent(80), visible);
        shade.track(140, 120);
        assert_eq!(shade.extent(120), visible - 60);
        shade.release(120, 120, false, true);
        assert_eq!(shade.extent(120), visible - 60);
        assert_eq!(shade.extent(400), EXTENT);

        shade.settle(false, 500, false);
        let visible = shade.extent(580);
        shade.begin_from(200, visible, false, 580);
        shade.track(300, 620);
        shade.release(620, 620, false, true);
        assert_eq!(shade.extent(620), visible + 100);
        assert_eq!(shade.extent(900), 0);
    }

    #[test]
    fn begin_never_resets_a_reopened_settling_shade_to_zero() {
        let mut shade = Shade::new();
        shade.settle(true, 0, true);
        shade.settle(false, 100, false);
        let visible = shade.extent(160);
        shade.begin_from(100, shade.extent(160), false, 160);
        assert_eq!(shade.extent(160), visible);
        shade.track(140, 200);
        shade.release(200, 200, false, false);
        assert_eq!(shade.extent(200), visible + 40);
        assert_eq!(shade.extent(500), EXTENT);
    }
}
