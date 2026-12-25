//! Bounded public presentation, sharing the navigation clock. Private scenes
//! stay with Workspace; a close is drained by the existing service effect lane.
use super::*;
use crate::navigation::{Animation, Direction, Motion, Spec};
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Finish {
    Resize,
    Minimize,
    Close,
}
#[derive(Clone, Copy)]
pub(super) struct Transition {
    pub window: WindowId,
    pub clock: Motion<Bounds>,
    pub finish: Finish,
}
impl UiState {
    pub(crate) fn desktop_visual_bounds(&self, app: AppId) -> Option<Bounds> {
        self.desktop_bounds_at(app, self.desktop_windows.presentation_at)
    }
    pub(crate) fn desktop_bounds_at(&self, app: AppId, now: u64) -> Option<Bounds> {
        let w = self.desktop_windows.owner.get(app)?;
        let mut b = w.bounds;
        if layout::desktop::ENABLED {
            if let Some(m) =
                self.desktop_windows.transitions[usize::from(w.slot)].filter(|m| m.window == w.id())
            {
                let p = m.clock.progress(now);
                let a = m.clock.from;
                let z = m.clock.to;
                b = Bounds::new(
                    crate::launcher_space::mix(a.x, z.x, p),
                    crate::launcher_space::mix(a.y, z.y, p),
                    crate::launcher_space::mix(a.width, z.width, p),
                    crate::launcher_space::mix(a.height, z.height, p),
                );
            } else if let Some((_, start)) =
                self.desktop_windows.opening.filter(|(id, _)| *id == app)
            {
                let p = (now.saturating_sub(start).min(180) * 1024 / 180) as i32;
                if !self.reduced_motion {
                    b.y += 12 * (1024 - crate::navigation::reveal(p, 0, 1024)) / 1024;
                }
            }
        }
        Some(b)
    }
    pub(super) fn window_transition(
        &mut self,
        app: AppId,
        from: Bounds,
        to: Bounds,
        finish: Finish,
        now: u64,
    ) -> bool {
        if !layout::desktop::ENABLED
            || self.reduced_motion
            || self.navigation_spec().animation == Animation::None
        {
            return false;
        }
        let Some(w) = self.desktop_windows.owner.get(app) else {
            return false;
        };
        self.desktop_windows.transitions[usize::from(w.slot)] = Some(Transition {
            window: w.id(),
            clock: Motion::new(
                from,
                to,
                Direction::Forward,
                Spec::new(
                    Animation::Fade,
                    if finish == Finish::Resize { 200 } else { 160 },
                ),
                now,
            ),
            finish,
        });
        self.desktop_windows.presentation_at = now;
        self.mark_dirty();
        true
    }
    pub(crate) fn desktop_transitions_animating(&self, now: u64) -> bool {
        self.desktop_windows
            .transitions
            .iter()
            .flatten()
            .any(|m| m.clock.active(now))
    }
    pub(crate) fn desktop_transitions_final_frame(&self, now: u64, last: u64) -> bool {
        self.desktop_windows
            .transitions
            .iter()
            .flatten()
            .any(|m| m.clock.active(last) && !m.clock.active(now))
    }
    pub(super) fn transition_opacity(&self, app: AppId, now: u64) -> u8 {
        self.desktop_windows
            .owner
            .get(app)
            .and_then(|w| {
                self.desktop_windows.transitions[usize::from(w.slot)].filter(|m| m.window == w.id())
            })
            .filter(|m| m.finish != Finish::Resize)
            .map_or(255, |m| ((1024 - m.clock.progress(now)) * 255 / 1024) as u8)
    }
    pub(super) fn transition_blocks(&self, app: AppId, now: u64) -> bool {
        self.desktop_windows.owner.get(app).is_some_and(|w| {
            self.desktop_windows.transitions[usize::from(w.slot)].is_some_and(|m| {
                m.window == w.id() && (m.finish != Finish::Resize || m.clock.active(now))
            })
        })
    }
    pub(in crate::state) fn cancel_transition(&mut self, app: AppId) {
        if let Some(w) = self.desktop_windows.owner.get(app) {
            self.desktop_windows.transitions[usize::from(w.slot)] = None;
        }
    }
    pub(super) fn maximize_desktop(&mut self, app: AppId, now: u64) {
        let Some(from) = self.desktop_bounds_at(app, now) else {
            return;
        };
        self.desktop_windows.owner.maximize(app);
        self.queue_desktop_viewport(app);
        if let Some(w) = self.desktop_windows.owner.get(app) {
            self.window_transition(app, from, w.bounds, Finish::Resize, now);
        }
        self.system_changed();
    }
    pub(crate) fn advance_desktop_transitions(&mut self, now: u64) {
        if !layout::desktop::ENABLED {
            self.desktop_windows.presentation_at = now;
            return;
        }
        let previous = self.desktop_windows.presentation_at;
        let regional = self.desktop_composition() && !self.animating_inner(now, false);
        for slot in 0..gen_desktop::windows::CAPACITY {
            let w = self
                .desktop_windows
                .owner
                .windows()
                .find(|w| usize::from(w.slot) == slot);
            let Some(w) = w else {
                continue;
            };
            let motion = self.desktop_windows.transitions[slot];
            let opening = self.desktop_windows.opening.filter(|(id, _)| *id == w.app);
            let changing = motion.is_some_and(|m| m.clock.active(previous) || m.clock.active(now))
                || opening.is_some_and(|(_, at)| previous < at.saturating_add(180) && now >= at);
            if changing {
                let old = self.desktop_bounds_at(w.app, previous).map(rect);
                let new = self.desktop_bounds_at(w.app, now).map(rect);
                if regional {
                    if let Some(r) = old {
                        self.mark_desktop_region(r.inset(-16));
                    }
                    if let Some(r) = new {
                        self.mark_desktop_region(r.inset(-16));
                    }
                } else {
                    self.mark_dirty();
                }
            }
        }
        self.desktop_windows.presentation_at = now;
        for slot in 0..gen_desktop::windows::CAPACITY {
            let Some(m) = self.desktop_windows.transitions[slot] else {
                continue;
            };
            if self
                .desktop_windows
                .owner
                .get(m.window.app)
                .is_none_or(|w| w.id() != m.window)
            {
                self.desktop_windows.transitions[slot] = None;
                continue;
            }
            if !m.clock.active(now) && m.finish != Finish::Close {
                if m.finish == Finish::Minimize {
                    self.desktop_windows.owner.minimize(m.window.app);
                }
                self.desktop_windows.transitions[slot] = None;
            }
        }
    }
    pub(crate) fn take_desktop_close(&mut self) -> Option<Effect> {
        for slot in 0..gen_desktop::windows::CAPACITY {
            if let Some(m) = self.desktop_windows.transitions[slot]
                && m.finish == Finish::Close
                && !m.clock.active(self.last_frame)
            {
                self.desktop_windows.transitions[slot] = None;
                if self
                    .desktop_windows
                    .owner
                    .get(m.window.app)
                    .is_some_and(|w| w.id() == m.window)
                {
                    return self.close_task_now(m.window.app, self.last_frame);
                }
            }
        }
        None
    }
    pub(in crate::state) fn animate_desktop_close(&mut self, app: AppId, now: u64) -> bool {
        let Some(w) = self.desktop_windows.owner.get(app).filter(|w| !w.minimized) else {
            return false;
        };
        if self.desktop_windows.transitions[usize::from(w.slot)]
            .is_some_and(|m| m.finish == Finish::Close)
        {
            return true;
        }
        let from = self.desktop_bounds_at(app, now).unwrap_or(w.bounds);
        if !self.window_transition(
            app,
            from,
            Bounds::new(from.x, from.y + 16, from.width, from.height),
            Finish::Close,
            now,
        ) {
            return false;
        }
        self.save_window();
        // Freeze the retained closing scene. Its already queued service work
        // must not be rearmed while the visible fade is draining.
        for slot in &mut self.desktop_windows.viewports {
            if slot.is_some_and(|s| s.value.app == app) {
                *slot = None;
            }
        }
        if self.modal == Some(Modal::Application(app)) {
            self.modal = None;
            self.clear_application_input();
            self.keyboard.blur();
        }
        true
    }
}
