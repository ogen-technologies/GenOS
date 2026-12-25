//! Route lifetime and interruption policy, separate from rendering and history.
use super::*;
use crate::navigation::{Direction, Motion, Route, Spec, Style};

impl UiState {
    pub fn navigation_spec(&self) -> Spec {
        Spec::new(
            self.desktop.navigation_animation(),
            Spec::default().duration_ms(),
        )
    }
    pub fn navigation_style(&self, now: u64) -> Option<Style> {
        self.navigation_motion(now)
            .map(|m| m.style(now).with_handedness(self.handedness()))
    }
    pub(crate) fn route(&self) -> Option<Route> {
        if self.modal.is_some() || self.screen.index().is_some() {
            return None;
        }
        Some(Route {
            screen: self.screen,
            privacy: if self.screen == Screen::Privacy {
                self.privacy_page()
            } else {
                PrivacyPage::Applications
            },
            scroll: if self.screen == Screen::Privacy {
                self.privacy_scroll_offset()
            } else {
                self.list_scroll_offset()
            },
        })
    }
    pub(crate) fn navigation_motion(&self, now: u64) -> Option<Motion> {
        self.route_motion.filter(|m| {
            !self.reduced_motion
                && m.active(now)
                && self.modal.is_none()
                && !self.window_compositing()
                && self.route()
                    == Some(if m.tracking() {
                        m.from
                    } else {
                        m.destination()
                    })
        })
    }
    pub(super) fn start_route_transition(
        &mut self,
        source: Option<Route>,
        direction: Direction,
        spec: Spec,
        now: u64,
    ) {
        let previous = self.route_motion.take();
        let (Some(from), Some(to)) = (source, self.route()) else {
            return;
        };
        // Route changes own their clock; the legacy sheet timer must not mute
        // a view configured without animation or add a second animation.
        self.motion_until = now;
        if from == to || self.reduced_motion || spec.animation == crate::navigation::Animation::None
        {
            return;
        }
        self.route_motion = Some(match previous {
            Some(mut m) if m.active(now) && m.destination() == from && m.source() == to => {
                // Preserve the active composition even when its caller supplied
                // a custom duration/style. Replacing it here would cause a jump.
                m.reverse(now);
                m
            }
            _ => Motion::new(from, to, direction, spec, now),
        });
        self.mark_dirty();
    }
}
