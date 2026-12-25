//! Bounded vertical scrolling, independent of application identity and permissions.
//! The catalog supplies a content extent; only visible rows need to be painted.
#[derive(Default)]
pub struct Scroll {
    offset: i32,
    origin: i32,
    last_y: i32,
    last_time: u64,
    motion: super::motion::History,
    from: i32,
    distance: i32,
    started: u64,
    until: u64,
}
impl Scroll {
    pub const fn new() -> Self {
        Self {
            offset: 0,
            origin: 0,
            last_y: 0,
            last_time: 0,
            motion: super::motion::History::new(0, 0),
            from: 0,
            distance: 0,
            started: 0,
            until: 0,
        }
    }
    pub fn offset(&self) -> i32 {
        self.offset
    }
    /// Freeze the currently displayed position and discard any pending inertia.
    pub fn stop(&mut self, max: i32) {
        self.set_offset(self.offset, max);
    }
    pub fn set_offset(&mut self, offset: i32, max: i32) {
        self.offset = offset.clamp(0, max.max(0));
        self.from = self.offset;
        self.distance = 0;
        self.motion = super::motion::History::new(self.last_y, self.last_time);
        self.until = 0;
    }
    pub fn begin(&mut self, y: i32, now: u64) {
        self.origin = self.offset.saturating_add(y);
        self.last_y = y;
        self.last_time = now;
        self.motion = super::motion::History::new(self.last_y, self.last_time);
        self.until = 0;
    }
    pub fn track(&mut self, y: i32, now: u64, max: i32) {
        self.track_residual(y, now, max);
    }
    /// Consume travel up to the content edge. Positive residue is downward
    /// finger travel beyond the upper edge, available to a parent gesture.
    pub fn track_residual(&mut self, y: i32, now: u64, max: i32) -> i32 {
        let requested = self.origin.saturating_sub(y);
        self.offset = requested.clamp(0, max.max(0));
        let residual = self.offset.saturating_sub(requested);
        if requested != self.offset {
            // Discard excess travel at an edge; reversing the finger must move
            // content immediately, without paying back invisible overscroll.
            self.origin = self.offset.saturating_add(y);
        }
        self.motion.observe(y, now);
        self.last_y = y;
        self.last_time = now;
        residual
    }
    /// Keep the last measured velocity when release repeats the last position,
    /// but incorporate a coalesced final coordinate before starting inertia.
    pub fn release_at(&mut self, y: i32, now: u64, reduced: bool, cancel: bool, max: i32) {
        self.release_at_sampled(y, now, now, reduced, cancel, max);
    }
    pub fn release_at_sampled(
        &mut self,
        y: i32,
        observed: u64,
        now: u64,
        reduced: bool,
        cancel: bool,
        max: i32,
    ) {
        if !cancel && y != self.last_y {
            self.track(y, observed, max);
        }
        self.release_sampled(observed, now, reduced, cancel, max);
    }
    pub fn release(&mut self, now: u64, reduced: bool, cancel: bool, max: i32) {
        self.release_sampled(now, now, reduced, cancel, max);
    }
    pub fn release_sampled(
        &mut self,
        observed: u64,
        now: u64,
        reduced: bool,
        cancel: bool,
        max: i32,
    ) {
        self.from = self.offset;
        self.distance = if reduced || cancel || observed.saturating_sub(self.last_time) > 100 {
            0
        } else {
            self.offset
                .saturating_add(-self.motion.velocity(observed, 1800) / 10)
                .clamp(0, max.max(0))
                - self.offset
        };
        self.started = now;
        self.until = if self.distance == 0 {
            now
        } else {
            now.saturating_add(200)
        };
    }
    pub fn advance(&mut self, now: u64, max: i32) {
        if self.until > 0 {
            self.offset = (i64::from(self.from)
                + i64::from(self.distance)
                    * i64::from(super::pager::ease(now.saturating_sub(self.started), 200))
                    / 1024)
                .clamp(0, i64::from(max.max(0))) as i32;
        }
        self.offset = self.offset.clamp(0, max.max(0));
    }
    pub fn animating(&self, now: u64) -> bool {
        now < self.until
    }
    pub fn destination(&self) -> i32 {
        if self.until > 0 {
            self.from.saturating_add(self.distance)
        } else {
            self.offset
        }
    }
    /// Snap a paged owner with the same bounded easing as list inertia.
    pub fn settle_to(&mut self, target: i32, max: i32, now: u64, reduced: bool) {
        let target = target.clamp(0, max.max(0));
        if reduced {
            self.set_offset(target, max);
        } else {
            self.from = self.offset;
            self.distance = target - self.offset;
            self.started = now;
            self.until = if self.distance == 0 {
                now
            } else {
                now.saturating_add(200)
            };
        }
    }
    pub fn final_frame(&self, now: u64, last: u64) -> bool {
        last < self.until && now >= self.until
    }
}

#[cfg(test)]
mod tests {
    use super::Scroll;
    #[test]
    fn parent_receives_only_travel_beyond_the_upper_content_edge() {
        let mut scroll = Scroll::new();
        scroll.set_offset(80, 100);
        scroll.begin(100, 1000);
        assert_eq!(scroll.track_residual(150, 1050, 100), 0);
        assert_eq!(scroll.offset(), 30);
        assert_eq!(scroll.track_residual(190, 1090, 100), 10);
        assert_eq!(scroll.offset(), 0);
        assert_eq!(scroll.track_residual(195, 1100, 100), 5);
        assert_eq!(scroll.track_residual(185, 1110, 100), 0);
        assert_eq!(
            scroll.offset(),
            10,
            "reversal has no invisible overscroll debt"
        );
        assert!(scroll.track_residual(0, 1200, 100) < 0);
        assert_eq!(scroll.offset(), 100);
    }
}
