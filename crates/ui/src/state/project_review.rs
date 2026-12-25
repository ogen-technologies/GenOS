//! Exact, single-use I/O consent. No transport, policy or credentials in UI.
use super::*;
use alloc::boxed::Box;
use gen_app_contract::project_review::Review;
pub(crate) struct State {
    pub current: Option<Box<Review>>,
    pub pending: bool,
    pub failed: bool,
    armed: bool,
    pub touch: Option<(i32, i32)>,
    pub selected: Option<bool>,
    pub scroll: scroll::Scroll,
    pub started: u64,
    scrolling: bool,
    scrollable: bool,
    watermark: (u64, u64),
}
impl State {
    pub const fn new() -> Self {
        Self {
            current: None,
            pending: false,
            failed: false,
            armed: false,
            touch: None,
            selected: None,
            scroll: scroll::Scroll::new(),
            started: 0,
            scrolling: false,
            scrollable: false,
            watermark: (0, 0),
        }
    }
    pub fn clear(&mut self) {
        self.current = None;
        self.pending = false;
        self.failed = false;
        self.armed = false;
        self.touch = None;
        self.selected = None;
        self.scroll = scroll::Scroll::new();
        self.scrolling = false;
        self.scrollable = false;
    }
    pub fn alpha(&self, now: u64, reduced: bool) -> u8 {
        if reduced {
            255
        } else {
            (super::pager::ease(now.saturating_sub(self.started), 160) * 255 / 1024) as u8
        }
    }
}
impl UiState {
    pub(super) fn project_review_presented(&mut self, now: u64) {
        if self.project_review_visible()
            && self.project_review.alpha(
                now,
                self.reduced_motion || self.graphics_mode().minimal_motion(),
            ) == 255
        {
            self.project_review.armed = true;
        }
    }
    pub(super) fn prune_project_review(&mut self) {
        if self.project_review.current.as_ref().is_some_and(|r| {
            self.workspace.task(r.app).is_none() || self.catalog_item(r.app).is_none()
        }) {
            self.project_review.clear();
            self.system_changed();
        }
    }
    pub fn project_review(&self) -> Option<&Review> {
        self.project_review_visible()
            .then_some(self.project_review.current.as_deref())
            .flatten()
    }
    pub fn project_review_pending(&self) -> bool {
        self.project_review.pending
    }
    pub(crate) fn project_review_visible(&self) -> bool {
        self.project_review.current.is_some()
            && !self.session_covered()
            && !self.public_calls_expanded()
    }
    pub fn show_project_review(&mut self, review: Review, now: u64) -> bool {
        if self.session_covered()
            || self.project_credentials.request.is_some()
            || review.validate().is_err()
            || self.workspace.task(review.app).is_none()
        {
            return false;
        }
        let identity = (review.epoch, review.token);
        if let Some(current) = self.project_review.current.as_ref()
            && (current.epoch, current.token) == identity
        {
            return **current == review;
        }
        if identity <= self.project_review.watermark {
            return false;
        }
        self.project_review.clear();
        self.project_review.watermark = identity;
        self.project_review.current = Some(Box::new(review));
        self.project_review.started = now;
        self.press = None;
        self.back_gesture = None;
        self.keyboard.blur();
        self.native_routes.cancel_motion();
        self.cancel_application_pointer(now);
        self.system_changed();
        true
    }
    pub fn finish_project_review(&mut self, token: u64, epoch: u64, _now: u64) -> bool {
        if !self
            .project_review
            .current
            .as_ref()
            .is_some_and(|r| r.token == token && r.epoch == epoch)
        {
            return false;
        }
        self.project_review.clear();
        self.system_changed();
        true
    }
    pub fn retry_project_review(&mut self, token: u64, epoch: u64, _now: u64) -> bool {
        if !self
            .project_review
            .current
            .as_ref()
            .is_some_and(|r| r.token == token && r.epoch == epoch)
            || !self.project_review.pending
        {
            return false;
        }
        self.project_review.pending = false;
        self.project_review.failed = true;
        self.project_review.touch = None;
        self.project_review.selected = None;
        self.system_changed();
        true
    }
    pub fn project_review_target(&self, approved: bool) -> Option<crate::Rect> {
        if !self.project_review_visible()
            || self.project_review.pending
            || !self.project_review.armed
        {
            return None;
        }
        let g = layout::project_review::layout(self.handedness());
        Some(if approved { g.allow } else { g.refuse })
    }
    pub(super) fn decide_project_review(
        &mut self,
        token: u64,
        epoch: u64,
        approved: bool,
    ) -> Option<Effect> {
        if !self.project_review_visible()
            || self.project_review.pending
            || approved && !self.project_review.armed
            || self
                .project_review
                .current
                .as_ref()
                .is_none_or(|r| r.token != token || r.epoch != epoch)
        {
            return None;
        }
        self.project_review.pending = true;
        self.project_review.failed = false;
        self.project_review.touch = None;
        self.project_review.selected = None;
        self.system_changed();
        Some(Effect::ProjectReviewDecision(token, epoch, approved))
    }
    fn project_review_max(&self) -> i32 {
        let g = layout::project_review::layout(self.handedness());
        self.project_review.current.as_ref().map_or(0, |r| {
            (layout::project_review::content_height(r, g.content.w) - g.content.h).max(0)
        })
    }
    pub(super) fn advance_project_review(&mut self, now: u64) {
        if self.project_review.current.is_none() {
            return;
        }
        let active = self.project_review.scroll.animating(self.last_frame);
        self.project_review
            .scroll
            .advance(now, self.project_review_max());
        if active {
            self.mark_dirty();
        }
    }
    pub(super) fn project_review_key(
        &mut self,
        code: gen_hal::KeyCode,
        reverse: bool,
        _now: u64,
    ) -> Option<Option<Effect>> {
        if !self.project_review_visible() {
            return None;
        }
        let review = self.project_review.current.as_ref()?;
        let (token, epoch) = (review.token, review.epoch);
        if self.project_review.pending {
            return Some(None);
        }
        if !self.project_review.armed && code != gen_hal::KeyCode::Escape {
            return Some(None);
        }
        match code {
            gen_hal::KeyCode::Escape => {
                return Some(self.decide_project_review(token, epoch, false));
            }
            gen_hal::KeyCode::Tab => {
                self.project_review.selected =
                    Some(self.project_review.selected.map_or(reverse, |old| !old));
                self.mark_dirty();
            }
            gen_hal::KeyCode::Enter if self.project_review.selected.is_some() => {
                return Some(self.decide_project_review(
                    token,
                    epoch,
                    self.project_review.selected.unwrap_or(false),
                ));
            }
            _ => {}
        }
        Some(None)
    }
    pub(super) fn project_review_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
    ) -> Option<Option<Effect>> {
        if !self.project_review_visible() {
            return None;
        }
        if self.project_review.pending || !self.project_review.armed {
            return Some(None);
        }
        let g = layout::project_review::layout(self.handedness());
        let observed = self.motion_time(now);
        match phase {
            Phase::Down => {
                self.project_review.touch = Some((x, y));
                self.project_review.scrolling = false;
                self.project_review.scrollable = g.content.contains(x, y);
                if self.project_review.scrollable {
                    self.project_review.scroll.begin(y, observed);
                }
            }
            Phase::Move => {
                if self.project_review.scrollable
                    && self
                        .project_review
                        .touch
                        .is_some_and(|(_, sy)| y.abs_diff(sy) > 12)
                {
                    self.project_review.scrolling = true;
                }
                if self.project_review.scrolling {
                    self.project_review
                        .scroll
                        .track(y, observed, self.project_review_max());
                    self.mark_dirty();
                }
            }
            Phase::Cancel => {
                self.project_review.touch = None;
                self.project_review.scrolling = false;
                self.project_review.scroll.release_sampled(
                    observed,
                    now,
                    self.reduced_motion,
                    true,
                    self.project_review_max(),
                );
            }
            Phase::Up => {
                if self.project_review.scrolling {
                    self.project_review.scroll.release_at_sampled(
                        y,
                        observed,
                        now,
                        self.reduced_motion,
                        false,
                        self.project_review_max(),
                    );
                    self.project_review.touch = None;
                    self.project_review.scrolling = false;
                    self.mark_dirty();
                    return Some(None);
                }
                let Some((sx, sy)) = self.project_review.touch.take() else {
                    return Some(None);
                };
                if x.abs_diff(sx) > 12 || y.abs_diff(sy) > 12 {
                    return Some(None);
                }
                let hit = |r: crate::Rect| r.contains(sx, sy) && r.contains(x, y);
                let decision = if hit(g.allow) {
                    Some(true)
                } else if hit(g.refuse) || hit(g.back) {
                    Some(false)
                } else {
                    None
                };
                if let Some(approved) = decision {
                    let r = self.project_review.current.as_ref()?;
                    return Some(self.decide_project_review(r.token, r.epoch, approved));
                }
            }
        }
        Some(None)
    }
}
