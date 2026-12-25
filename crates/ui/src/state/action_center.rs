//! Trusted, bounded consent presentation. No policy/storage logic in gestures.
use super::*;
use crate::layout::action_center::{self as geometry, ALLOW, CANCEL, REMEMBER};
use alloc::boxed::Box;
use gen_app_contract::actions::{Command, GRANT_CAPACITY, GrantSummary, ReviewView};
pub(crate) struct Center {
    pub review: Option<Box<ReviewView>>,
    pub app: Option<AppId>,
    pub grants: [Option<GrantSummary>; GRANT_CAPACITY],
    pub remember: bool,
    pub busy: bool,
    touch: Option<(i32, i32)>,
    pub scroll: scroll::Scroll,
    scrolling: bool,
    scrollable: bool,
    pub started: u64,
}
impl Center {
    pub const fn new() -> Self {
        Self {
            review: None,
            app: None,
            grants: [None; GRANT_CAPACITY],
            remember: false,
            busy: false,
            touch: None,
            scroll: scroll::Scroll::new(),
            scrolling: false,
            scrollable: false,
            started: 0,
        }
    }
    pub fn active(&self) -> bool {
        self.review.is_some() || self.app.is_some()
    }
    pub fn area(&self) -> crate::Rect {
        geometry::viewport(self.review.is_some())
    }
    pub fn max(&self) -> i32 {
        let content = if let Some(r) = &self.review {
            r.descriptor.parameters.iter().flatten().count() as i32 * geometry::PARAMETER_STEP
                + Resource::ALL
                    .iter()
                    .filter(|rsc| r.descriptor.permissions.contains(**rsc))
                    .count() as i32
                    * 28
                + 76
        } else {
            self.rows().count() as i32 * geometry::ROW_STEP
        };
        (content - self.area().h).max(0)
    }
    pub fn alpha(&self, now: u64, reduced: bool) -> u8 {
        if reduced {
            255
        } else {
            (super::pager::ease(now.saturating_sub(self.started), 160) * 255 / 1024) as u8
        }
    }
    pub fn rows(&self) -> impl Iterator<Item = GrantSummary> + '_ {
        self.grants
            .iter()
            .flatten()
            .copied()
            .filter(|g| self.app.is_some_and(|id| id == g.caller || id == g.target))
    }
}
impl UiState {
    /// Erase private surfaces immediately but retain this administrative route.
    pub fn revoke_action_content(&mut self, now: u64) {
        let app = self.action_center.app;
        let started = self.action_center.started;
        self.revoke_private_content(now);
        self.action_center.app = app;
        self.action_center.started = started;
        self.action_center.busy = true;
    }
    pub fn action_review(&mut self, review: Option<ReviewView>, now: u64) {
        if self.session_covered() {
            return;
        }
        if review.is_none() && self.action_center.review.is_none() {
            return;
        }
        self.action_center.review = review.map(Box::new);
        self.action_center.scroll = scroll::Scroll::new();
        self.action_center.started = now;
        self.native_routes.cancel_motion();
        self.action_center.remember = false;
        self.action_center.busy = false;
        self.action_center.touch = None;
        self.press = None;
        self.back_gesture = None;
        self.keyboard.blur();
        self.system_changed();
    }
    pub fn set_action_grants(&mut self, grants: &[GrantSummary]) {
        let mut next = [None; GRANT_CAPACITY];
        for (a, b) in next.iter_mut().zip(grants) {
            *a = Some(*b);
        }
        if self.action_center.grants != next || self.action_center.busy {
            self.action_center.grants = next;
            self.action_center.busy = false;
            let max = self.action_center.max();
            self.action_center.scroll.stop(max);
            self.system_changed();
        }
    }
    pub(super) fn open_integrations(&mut self, id: AppId, now: u64) {
        self.action_center.app = Some(id);
        self.action_center.scroll = scroll::Scroll::new();
        self.action_center.started = now;
        self.action_center.touch = None;
        self.press = None;
        self.system_changed();
    }
    pub(super) fn dismiss_action(&mut self) -> Option<Effect> {
        if self.action_center.busy {
            return None;
        }
        let effect = self
            .action_center
            .review
            .take()
            .map(|r| Effect::Action(Command::Cancel(r.id)));
        self.action_center.app = None;
        self.action_center.touch = None;
        self.action_center.busy = false;
        self.system_changed();
        effect
    }
    pub(super) fn action_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
    ) -> Option<Option<Effect>> {
        if !self.action_center.active() {
            return None;
        }
        let observed = self.motion_time(now);
        match phase {
            Phase::Down => {
                self.action_center.touch = Some((x, y));
                self.action_center.scrollable = self.action_center.area().contains(x, y);
                self.action_center.scrolling = false;
                if self.action_center.scrollable {
                    self.action_center.scroll.begin(y, observed);
                }
            }
            Phase::Move => {
                if self.action_center.scrollable
                    && self
                        .action_center
                        .touch
                        .is_some_and(|(_, sy)| y.abs_diff(sy) > 14)
                {
                    self.action_center.scrolling = true;
                }
                if self.action_center.scrolling {
                    let max = self.action_center.max();
                    self.action_center.scroll.track(y, observed, max);
                    self.mark_dirty();
                    return Some(None);
                }
                if self
                    .action_center
                    .touch
                    .is_some_and(|(sx, sy)| x.abs_diff(sx) > 14 || y.abs_diff(sy) > 14)
                {
                    self.action_center.touch = None;
                }
            }
            Phase::Cancel => {
                self.action_center.touch = None;
                self.action_center.scrolling = false;
                let max = self.action_center.max();
                self.action_center.scroll.release_sampled(
                    observed,
                    now,
                    self.reduced_motion,
                    true,
                    max,
                );
            }
            Phase::Up => {
                if self.action_center.scrolling {
                    let max = self.action_center.max();
                    self.action_center.scroll.release_at_sampled(
                        y,
                        observed,
                        now,
                        self.reduced_motion,
                        false,
                        max,
                    );
                    self.action_center.touch = None;
                    self.action_center.scrolling = false;
                    self.mark_dirty();
                    return Some(None);
                }
                let Some((sx, sy)) = self.action_center.touch.take() else {
                    return Some(None);
                };
                let hit = |r: crate::Rect| r.contains(sx, sy) && r.contains(x, y);
                if self.action_center.busy {
                    return Some(None);
                }
                if self.action_center.review.is_some() {
                    if hit(CANCEL) {
                        return Some(self.dismiss_action());
                    }
                    if hit(REMEMBER) {
                        self.action_center.remember = !self.action_center.remember;
                        self.mark_dirty();
                    }
                    if hit(ALLOW) {
                        let id = self.action_center.review.as_ref()?.id;
                        self.action_center.busy = true;
                        self.mark_dirty();
                        return Some(Some(Effect::Action(Command::Confirm {
                            request: id,
                            remember: self.action_center.remember,
                        })));
                    }
                } else {
                    if hit(CANCEL) {
                        return Some(self.dismiss_action());
                    }
                    let selected = self
                        .action_center
                        .rows()
                        .enumerate()
                        .find_map(|(i, grant)| {
                            (self.action_center.area().contains(x, y)
                                && hit(geometry::row(i, self.action_center.scroll.offset())))
                            .then_some(grant)
                        });
                    if let Some(grant) = selected {
                        self.action_center.busy = true;
                        self.mark_dirty();
                        return Some(Some(Effect::Action(Command::Revoke(grant))));
                    }
                }
            }
        }
        Some(None)
    }
}
