//! Finger position is the single source for page geometry and wallpaper effects.
use crate::{WIDTH, theme::TRANSITION_MS};

pub(crate) fn ease(elapsed: u64, duration: u64) -> i32 {
    let t = elapsed.min(duration) * 1024 / duration;
    (1024 - (1024 - t).pow(3) / (1024 * 1024)) as i32
}

pub(crate) struct Pager {
    from: i32,
    started: u64,
    until: u64,
    tracking: bool,
}
impl Pager {
    pub const fn new() -> Self {
        Self {
            from: 0,
            started: 0,
            until: 0,
            tracking: false,
        }
    }
    pub fn offset(&self, now: u64) -> i32 {
        if self.tracking {
            self.from
        } else {
            self.from * (1024 - ease(now.saturating_sub(self.started), TRANSITION_MS)) / 1024
        }
    }
    pub fn track(&mut self, offset: i32) {
        self.from = offset.clamp(-(WIDTH as i32), WIDTH as i32);
        self.tracking = true;
    }
    pub fn settle(&mut self, offset: i32, now: u64, reduced: bool) {
        self.from = if reduced { 0 } else { offset };
        self.started = now;
        self.until = if self.from == 0 {
            now
        } else {
            now.saturating_add(TRANSITION_MS)
        };
        self.tracking = false;
    }
    pub fn animating(&self, now: u64) -> bool {
        !self.tracking && now < self.until
    }
    pub fn final_frame(&self, now: u64, last: u64) -> bool {
        !self.tracking && last < self.until && now >= self.until
    }
}
