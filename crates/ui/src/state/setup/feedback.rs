//! Presentation timing only: no credential values, coordinates or key history.
pub const RESPONSE_MS: u64 = 360;
pub const ARRIVAL_MS: u64 = super::STEP_MS;
#[derive(Default)]
pub(crate) struct Feedback {
    pub(super) response_at: Option<u64>,
    pub(super) arrival_at: Option<u64>,
}
impl Feedback {
    pub const fn new() -> Self {
        Self {
            response_at: None,
            arrival_at: None,
        }
    }
    pub fn respond(&mut self, now: u64) {
        self.response_at = Some(now);
    }
    pub fn clear_response(&mut self) {
        self.response_at = None;
    }
    pub fn arrive(&mut self, now: u64) {
        self.arrival_at = Some(now);
        self.response_at = None;
    }
    pub fn response(&self, now: u64, reduced: bool) -> i32 {
        if reduced {
            return 0;
        }
        self.response_at.map_or(0, |at| {
            1024 - super::super::pager::ease(now.saturating_sub(at), RESPONSE_MS)
        })
    }
    pub fn arrival(&self, now: u64, reduced: bool) -> i32 {
        if reduced {
            return 1024;
        }
        self.arrival_at.map_or(1024, |at| {
            super::super::pager::ease(now.saturating_sub(at), ARRIVAL_MS)
        })
    }
    pub fn active(&self, now: u64) -> bool {
        self.response_at
            .is_some_and(|at| now < at.saturating_add(RESPONSE_MS))
            || self
                .arrival_at
                .is_some_and(|at| now < at.saturating_add(ARRIVAL_MS))
    }
    pub fn final_frame(&self, last: u64, now: u64) -> bool {
        self.active(last) && !self.active(now)
    }
}
