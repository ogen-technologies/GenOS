//! One owner per pointer stream. Ownership is route identity, never paint revision.
use super::*;
#[derive(Clone, Copy, PartialEq, Eq)]
struct Owner {
    calls: bool,
    screen: Screen,
    modal: Option<Modal>,
    privacy: PrivacyPage,
    route: (u16, u16),
    application: Option<native_routes::Owner>,
    communication: Option<gen_app_contract::communication::Route>,
}
#[derive(Clone, Copy)]
pub(super) struct BackGesture {
    x: i32,
    y: i32,
    last_x: i32,
    last_at: u64,
    velocity: i32,
    motion: motion::History,
    owner: Owner,
    claimed: bool,
    native: bool,
    system: bool,
}
impl UiState {
    fn back_owner(&self) -> Owner {
        Owner {
            calls: self.public_calls_expanded(),
            screen: self.screen,
            application: self
                .presented_app()
                .and_then(|app| self.catalog_item(app.id).map(|r| r.route_owner)),
            communication: (self.modal == Some(Modal::Communication))
                .then_some(self.communication.route),
            modal: self.modal,
            privacy: self.privacy_page(),
            route: self
                .app_scene
                .as_ref()
                .map_or((0, 0), |s| (s.navigation.route, s.navigation.parent)),
        }
    }
    fn has_back_destination(&self) -> bool {
        if self.public_calls_expanded() {
            return true;
        }
        if self.session_covered()
            || self.action_center.active()
            || self.window_compositing()
            || self.closing
        {
            return false;
        }
        if self.presented_app().is_some()
            && self
                .app_scene
                .as_ref()
                .is_some_and(|s| s.chrome.can_go_back)
        {
            return true;
        }
        if self.modal == Some(Modal::Communication) {
            use gen_app_contract::communication::{CallsPage, Route};
            return self.keyboard.visible()
                || self.search_visible()
                || matches!(
                    self.communication.route,
                    Route::HistoryEntry { .. }
                        | Route::Conversation { .. }
                        | Route::Contact(_)
                        | Route::ManageContacts
                        | Route::ComposeMessage
                        | Route::Calls(CallsPage::History(_) | CallsPage::Voicemail)
                );
        }
        if self.presented_app().is_some() {
            return false;
        }
        self.modal.is_none()
            && self.screen.index().is_none()
            && self.screen != Screen::Settings
            && (self.navigation.peek().is_some()
                || (self.screen == Screen::Privacy
                    && self.privacy_page() != PrivacyPage::Applications))
    }
    fn preview_back(&mut self, now: u64) -> (bool, bool) {
        if self.public_calls_expanded() {
            return (false, false);
        }
        let spec = self.navigation_spec();
        if self.modal == Some(Modal::Communication)
            && (self.keyboard.visible() || self.search_visible())
        {
            return (false, false);
        }
        if self.reduced_motion || spec.animation != crate::navigation::Animation::Slide {
            return (false, false);
        }
        if let Some(app) = self.presented_app()
            && let Some(scene) = self.app_scene.as_ref()
        {
            return (self.native_routes.begin(app.id, scene, spec, now), false);
        }
        let to = self.privacy_parent_route().or_else(|| {
            self.navigation
                .peek()
                .filter(|p| p.modal.is_none() && p.screen.index().is_none())
                .map(|p| crate::navigation::Route {
                    screen: p.screen,
                    privacy: p.privacy,
                    scroll: p.offset,
                })
        });
        if let (Some(from), Some(to)) = (self.route(), to) {
            let mut m = crate::navigation::Motion::new(
                from,
                to,
                crate::navigation::Direction::Back,
                spec,
                now,
            );
            m.track(0);
            self.route_motion = Some(m);
            return (false, true);
        }
        (false, false)
    }
    fn settle_back(&mut self, g: BackGesture, progress: i32, commit: bool, now: u64) {
        let old = if g.system {
            self.route_motion.take()
        } else {
            None
        };
        if commit {
            self.close(now);
        }
        if g.native {
            self.native_routes.release(progress, commit, now);
        }
        if let Some(mut m) = old {
            m.settle(progress, commit, now);
            self.route_motion = Some(m);
        }
        self.mark_dirty();
    }
    pub(super) fn back_pointer(&mut self, x: i32, y: i32, phase: Phase, now: u64) -> bool {
        let observed = self.motion_time(now);
        // Recognition and velocity share logical coordinates. Only this owner
        // sees the conversion; application nodes and keyboards keep physical x.
        let x = self.handedness().x(x, 0, crate::WIDTH as i32);
        if phase == Phase::Down {
            self.back_gesture = None;
            let bottom = if self.keyboard.visible() {
                crate::keyboard::layout::PANEL.y
            } else {
                layout::tasks::EDGE.y
            };
            if self.has_back_destination()
                && !self.transitioning(now)
                && !self.native_routes.presented()
                && (0..=96).contains(&x)
                && y >= if self.header_visible() {
                    layout::HEADER_HEIGHT
                } else {
                    0
                }
                && y < bottom
            {
                self.back_gesture = Some(BackGesture {
                    x,
                    y,
                    last_x: x,
                    last_at: observed,
                    motion: motion::History::new(x, observed),
                    velocity: 0,
                    owner: self.back_owner(),
                    claimed: false,
                    native: false,
                    system: false,
                });
            }
            return false;
        }
        let Some(mut g) = self.back_gesture.take() else {
            return false;
        };
        // Cancellation may carry out-of-viewport sentinel coordinates. Settle
        // from the last composed point, never from an invalid new position.
        let point = if phase == Phase::Cancel { g.last_x } else { x };
        let dx = point.saturating_sub(g.x);
        let dy = y.saturating_sub(g.y);
        let progress = (i64::from(dx.max(0)) * 1024 / crate::WIDTH as i64).min(1024) as i32;
        if phase == Phase::Cancel || !self.has_back_destination() || g.owner != self.back_owner() {
            if g.claimed {
                self.press = None;
                if g.owner == self.back_owner() {
                    self.settle_back(g, progress, false, now);
                } else {
                    self.route_motion = None;
                    self.native_routes.cancel_motion();
                }
            }
            return g.claimed;
        }
        if !g.claimed {
            if dy.abs() > 14 && dy.abs() * 2 >= dx.max(0) || dx < -14 {
                return false;
            }
            // Inset gestures yield to horizontal controls, unlike the reserved edge.
            if g.x > 24
                && self.press.is_some_and(|p| {
                    matches!(
                        p.action,
                        Some(Action::RefractionSlider(_) | Action::SettingsSlider(_, _))
                    )
                })
            {
                return false;
            }
            if dx >= 14 && dx > dy.abs() * 2 {
                g.claimed = true;
                (g.native, g.system) = self.preview_back(now);
                self.press = None;
                self.drag = None;
                self.keyboard.cancel();
                self.list_scroll.stop(self.list_max());
                let max = self.privacy_scroll_max();
                self.privacy.scroll_mut().stop(max);
            }
        }
        if x != g.last_x {
            g.motion.observe(x, observed);
            g.velocity = g.motion.velocity(observed, 4000);
            g.last_x = x;
            g.last_at = observed;
        } else if observed.saturating_sub(g.last_at) > 100 {
            g.velocity = 0;
        }
        if g.claimed {
            if g.native {
                self.native_routes.track(progress);
            }
            if g.system
                && let Some(m) = &mut self.route_motion
            {
                m.track(progress);
            }
            self.mark_dirty();
        }
        if phase == Phase::Up {
            let flick = g.x <= 24 && dx >= 32 && g.velocity >= 300;
            let commit =
                g.claimed && dx > dy.abs() * 2 && g.velocity > -300 && (flick || dx >= 112);
            if g.claimed {
                self.settle_back(g, progress, commit, now);
            }
            return g.claimed;
        }
        self.back_gesture = Some(g);
        g.claimed
    }
}
