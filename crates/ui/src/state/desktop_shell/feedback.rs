//! One mouse feedback owner and one delayed wake, with no per-icon timer.
use super::*;
use gen_desktop::{catalog::Control, windows::WindowId};
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Target {
    Applications,
    Overview,
    Search,
    CloseSearch,
    Keyboard,
    Control(Control),
    App(AppId),
    Chrome(WindowId, u8),
}
#[derive(Clone, Copy)]
pub(crate) struct Hover {
    pub target: Target,
    pub rect: Rect,
    since: u64,
}
impl UiState {
    pub(crate) fn dismiss_desktop_feedback(&mut self) {
        if let Some(h) = self.desktop_shell.hover.take() {
            self.mark_desktop_region(h.rect.inset(-4));
            self.mark_desktop_region(self.desktop_hint_rect(h));
        }
    }
    fn feedback_target(action: Action) -> Option<Target> {
        Some(match action {
            Action::Desktop(DesktopAction::Applications) => Target::Applications,
            Action::Desktop(DesktopAction::Overview) => Target::Overview,
            Action::Search | Action::FocusSearch(_) => Target::Search,
            Action::CloseSearch => Target::CloseSearch,
            Action::ToggleKeyboard => Target::Keyboard,
            Action::Control(c) => Target::Control(c),
            Action::Launch(app) | Action::ResumeTask(app) => Target::App(app),
            _ => return None,
        })
    }
    pub(crate) fn desktop_hovered(&self, action: Action, rect: Rect) -> bool {
        self.desktop_shell
            .hover
            .is_some_and(|h| Some(h.target) == Self::feedback_target(action) && h.rect == rect)
    }
    pub(crate) fn desktop_chrome_hovered(&self, w: WindowId, index: u8) -> bool {
        self.desktop_shell
            .hover
            .is_some_and(|h| h.target == Target::Chrome(w, index))
    }
    pub(crate) fn track_desktop_feedback(&mut self, x: i32, y: i32, now: u64) {
        if !layout::desktop::ENABLED {
            return;
        }
        let target = if self.desktop_root()
            && !self.desktop_windows_interacting()
            && matches!(
                self.modal,
                None | Some(Modal::Controls | Modal::Application(_))
            ) {
            let header = self.header_layout_at(now);
            if y < layout::HEADER_HEIGHT && self.header_interactive() {
                if header.logo.inset(-6).contains(x, y) {
                    Some((Target::Overview, header.logo.inset(-6)))
                } else if self.keyboard.focused()
                    && (!self.home_search_visible()
                        || self.desktop_header_search(now).details_alpha() > 0)
                    && self.desktop_keyboard_button(now).contains(x, y)
                {
                    Some((Target::Keyboard, self.desktop_keyboard_button(now)))
                } else if self.search_visible()
                    && self.desktop_header_search(now).details_alpha() > 0
                    && self.search_layout(now).close.contains(x, y)
                {
                    Some((Target::CloseSearch, self.search_layout(now).close))
                } else if self.desktop_header_search(now).field.contains(x, y)
                    && !self.search_visible()
                {
                    Some((Target::Search, self.desktop_header_search(now).field))
                } else if self.modal != Some(Modal::Controls) {
                    (0..5).find_map(|i| {
                        header
                            .slot(i)
                            .contains(x, y)
                            .then(|| {
                                self.desktop.shortcuts()[i]
                                    .map(|c| (Target::Control(c), header.slot(i)))
                            })
                            .flatten()
                    })
                } else {
                    None
                }
            } else if let Some((a, r)) = self
                .desktop_dock_at(now)
                .find(|(a, r)| self.desktop_dock_alpha(*a, now) >= 128 && r.contains(x, y))
            {
                Self::feedback_target(a).map(|t| (t, r))
            } else if self.modal == Some(Modal::Controls) && self.controls_expanded(now) {
                Control::ALL.into_iter().find_map(|control| {
                    let rect = self.control_rect(control, now);
                    self.hit_control(control, x, y, now)
                        .then_some((Target::Control(control), rect))
                })
            } else if self.desktop_canvas() {
                self.desktop_windows
                    .owner
                    .windows()
                    .rev()
                    .find(|w| {
                        !w.minimized
                            && self.desktop_window_interactive(w.app, now)
                            && super::super::desktop_windows::rect(w.bounds).contains(x, y)
                    })
                    .and_then(|w| {
                        self.desktop_window_controls(w)
                            .into_iter()
                            .enumerate()
                            .find(|(_, r)| r.contains(x, y))
                            .map(|(i, r)| (Target::Chrome(w.id(), i as u8), r))
                    })
            } else {
                None
            }
        } else {
            None
        };
        if self.desktop_shell.hover.map(|h| (h.target, h.rect)) == target {
            return;
        }
        if let Some(h) = self.desktop_shell.hover {
            self.mark_desktop_region(h.rect.inset(-4));
            self.mark_desktop_region(self.desktop_hint_rect(h));
        }
        self.desktop_shell.hover = target.map(|(target, rect)| Hover {
            target,
            rect,
            since: now,
        });
        if let Some(h) = self.desktop_shell.hover {
            self.mark_desktop_region(h.rect.inset(-4));
        }
    }
    fn desktop_hint_rect(&self, h: Hover) -> Rect {
        let width =
            (crate::typography::width(self.desktop_hint_label(h.target), crate::Font::Small) + 24)
                .clamp(48, 260);
        Rect::new(
            (h.rect.x + (h.rect.w - width) / 2).clamp(8, crate::WIDTH as i32 - width - 8),
            if h.rect.y < layout::HEADER_HEIGHT {
                layout::HEADER_HEIGHT + 8
            } else {
                (h.rect.y - 34).max(layout::HEADER_HEIGHT + 8)
            },
            width,
            28,
        )
    }
    pub(crate) fn desktop_hint_label(&self, t: Target) -> &str {
        self.tr(match t {
            Target::Applications => "Applications",
            Target::Overview => "Supervision",
            Target::Search => "Rechercher",
            Target::CloseSearch => "Fermer la recherche",
            Target::Keyboard => "Clavier visuel",
            Target::Control(c) => c.name(),
            Target::App(id) => return self.app_label(id),
            Target::Chrome(w, i) => match i {
                0 => "Réduire",
                1 => {
                    if self.desktop_window(w.app).is_some_and(|w| w.maximized()) {
                        "Restaurer"
                    } else {
                        "Agrandir"
                    }
                }
                _ => "Fermer",
            },
        })
    }
    pub(crate) fn desktop_tooltip(&self, now: u64) -> Option<(Rect, &str)> {
        let h = self.desktop_shell.hover?;
        (now >= h.since.saturating_add(550) && self.desktop_root())
            .then(|| (self.desktop_hint_rect(h), self.desktop_hint_label(h.target)))
    }
    pub(crate) fn desktop_tooltip_deadline(&self) -> Option<u64> {
        let h = self.desktop_shell.hover?;
        let at = h.since.saturating_add(550);
        (at > self.last_frame).then_some(at)
    }
    pub(crate) fn advance_desktop_shell(&mut self, now: u64) {
        if !layout::desktop::ENABLED {
            return;
        }
        if let Some(hover) = self.desktop_shell.hover {
            let stale = match hover.target {
                Target::Search => {
                    self.search_visible() || hover.rect != self.desktop_header_search(now).field
                }
                Target::CloseSearch => {
                    !self.search_active() || hover.rect != self.desktop_header_search(now).close
                }
                Target::Keyboard => {
                    !self.keyboard.focused() || hover.rect != self.desktop_keyboard_button(now)
                }
                _ => false,
            };
            if stale {
                self.dismiss_desktop_feedback();
            }
        }
        let count = self.desktop_dock().count() as i32;
        if count != self.desktop_shell.dock_count {
            let old = self.desktop_shell.dock_count;
            self.desktop_shell.dock_count = count;
            self.desktop_shell.dock_motion = (!self.reduced_motion
                && self.navigation_spec().animation != crate::navigation::Animation::None)
                .then(|| {
                    crate::navigation::Motion::new(
                        old,
                        count,
                        crate::navigation::Direction::Forward,
                        crate::navigation::Spec::new(crate::navigation::Animation::Fade, 180),
                        now,
                    )
                });
        }
    }
}
