//! PC shell policy. Public placement and navigation only; task execution and
//! privileged settings continue through their existing typed host effects.
use super::*;
use crate::Rect;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopAction {
    Applications,
    Overview,
}
pub(crate) struct DesktopShell {
    pub hover: Option<feedback::Hover>,
    dock_motion: Option<crate::navigation::Motion<i32>>,
    dock_count: i32,
    pub settings: Screen,
    history: [Option<Screen>; 16],
    depth: usize,
    apps: Option<crate::navigation::Motion<i32>>,
    pub settings_motion: Option<crate::navigation::Motion<Screen>>,
}
impl DesktopShell {
    pub const fn new() -> Self {
        Self {
            settings: Screen::Settings,
            hover: None,
            dock_motion: None,
            dock_count: 4,
            history: [None; 16],
            depth: 0,
            apps: None,
            settings_motion: None,
        }
    }
    pub fn reset_settings(&mut self) {
        self.settings = Screen::Settings;
        self.history.fill(None);
        self.depth = 0;
        self.settings_motion = None;
        self.hover = None;
    }
    pub fn clear(&mut self) {
        *self = Self::new();
    }
}
impl UiState {
    pub(crate) fn desktop_header_search(&self, now: u64) -> layout::desktop::HeaderSearch {
        let search = if self.home_search_visible() {
            if self.search_visible() {
                self.search_progress(now)
            } else {
                1024
            }
        } else {
            0
        };
        let controls = if self.modal == Some(Modal::Controls) {
            self.progress(now) as i32
        } else {
            0
        };
        layout::desktop::HeaderSearch::new(search, controls)
    }
    pub fn desktop_keyboard_button(&self, now: u64) -> Rect {
        if self.home_search_visible() {
            self.desktop_header_search(now).keyboard
        } else {
            layout::desktop::keyboard_button()
        }
    }
    /// Public navigation progression, shared by paint, input and diagnostics.
    pub fn desktop_apps_extent(&self, now: u64) -> i32 {
        self.desktop_shell.apps.map_or(
            if self.screen == Screen::Applications {
                1024
            } else {
                0
            },
            |m| crate::launcher_space::mix(m.from, m.to, m.progress(now)),
        )
    }
    pub(crate) fn desktop_shell_animating(&self, now: u64, apps_panel: bool) -> bool {
        layout::desktop::ENABLED
            && (self
                .desktop_shell
                .dock_motion
                .is_some_and(|m| m.active(now))
                || (apps_panel && self.desktop_shell.apps.is_some_and(|m| m.active(now)))
                || self
                    .desktop_shell
                    .settings_motion
                    .is_some_and(|m| m.active(now)))
    }
    /// Damage for a tick owned exclusively by the catalogue slide. An input,
    /// status update, independent animation or end pose uses the ordinary
    /// invalidation path. Both old and new silhouettes must be repainted.
    pub(crate) fn apps_slide_damage(&self, now: u64) -> Option<Rect> {
        let motion = self.desktop_shell.apps?;
        if !self.desktop_root()
            || self.modal.is_some()
            || self.editing()
            || self.search_active()
            || self.group_presentation(now).is_some()
            || self.desktop_window_count() != 0
            || !motion.started_at(self.motion_start)
            || !motion.active(self.last_frame)
            || !motion.active(now)
            || self.frame_due(now, 1, false)
        {
            return None;
        }
        let old = self.launcher_layout(self.last_frame).content.inset(-24);
        let new = self.launcher_layout(now).content.inset(-24);
        let x = old.x.min(new.x);
        let y = old.y.min(new.y);
        // Includes both poses, the 16-unit shell inset and its outer shadow.
        Some(Rect::new(
            x,
            y,
            (old.x + old.w).max(new.x + new.w) - x,
            (old.y + old.h).max(new.y + new.h) - y,
        ))
    }
    pub(crate) fn desktop_shell_final_frame(&self, now: u64, last: u64) -> bool {
        layout::desktop::ENABLED
            && [
                self.desktop_shell
                    .dock_motion
                    .map(|m| (m.active(last), m.active(now))),
                self.desktop_shell
                    .apps
                    .map(|m| (m.active(last), m.active(now))),
                self.desktop_shell
                    .settings_motion
                    .map(|m| (m.active(last), m.active(now))),
            ]
            .into_iter()
            .flatten()
            .any(|(old, new)| old && !new)
    }

    pub(crate) fn desktop_root(&self) -> bool {
        layout::desktop::ENABLED && self.screen.index().is_some() && !self.session_covered()
    }
    pub(crate) fn widget_surface(&self) -> bool {
        self.screen == Screen::Widgets
            || (self.desktop_root() && self.modal == Some(Modal::Controls))
    }
    pub(crate) fn widget_surface_uncovered(&self) -> bool {
        self.widget_surface()
            && (self.modal.is_none()
                || (self.desktop_root() && self.modal == Some(Modal::Controls)))
    }
    pub fn settings_screen(&self) -> Screen {
        if layout::desktop::ENABLED && self.desktop_window(AppId::Settings).is_some() {
            self.desktop_shell.settings
        } else {
            self.screen
        }
    }
    pub(crate) fn settings_blocked(&self) -> bool {
        if layout::desktop::ENABLED {
            self.modal != Some(Modal::Application(AppId::Settings)) || !self.desktop_canvas()
        } else {
            self.modal.is_some()
        }
    }
    pub fn desktop_dock(&self) -> impl Iterator<Item = (Action, Rect)> + '_ {
        self.desktop_dock_at(self.last_frame)
    }
    pub(crate) fn desktop_dock_alpha(&self, action: Action, now: u64) -> u8 {
        let Some(m) = self.desktop_shell.dock_motion.filter(|m| m.to > m.from) else {
            return 255;
        };
        if matches!(action, Action::ResumeTask(_))
            && self
                .desktop_dock_at(now)
                .position(|(a, _)| a == action)
                .is_some_and(|i| i as i32 >= m.from - 1)
        {
            (crate::navigation::reveal(m.progress(now), 384, 1024) * 255 / 1024) as u8
        } else {
            255
        }
    }
    pub(crate) fn desktop_dock_at(&self, now: u64) -> impl Iterator<Item = (Action, Rect)> + '_ {
        use DesktopAction::*;
        let mut items = [None; gen_desktop::windows::CAPACITY + 4];
        items[0] = Some(Action::Desktop(Overview));
        items[1] = Some(Action::Launch(AppId::Contacts));
        items[2] = Some(Action::Launch(AppId::Messages));
        let mut n = 3;
        let mut generation = 0;
        for _ in 0..gen_desktop::windows::CAPACITY {
            let Some(w) = self
                .desktop_windows
                .owner
                .windows()
                .filter(|w| w.generation > generation)
                .min_by_key(|w| w.generation)
            else {
                break;
            };
            generation = w.generation;
            if !matches!(w.app, AppId::Contacts | AppId::Messages) {
                items[n] = Some(Action::ResumeTask(w.app));
                n += 1;
            }
        }
        items[n] = Some(Action::Desktop(Applications));
        n += 1;
        let step = gen_desktop::windows::DESKTOP_DOCK_SLOT;
        let left = (crate::WIDTH as i32 - n as i32 * step) / 2;
        items.into_iter().flatten().enumerate().map(move |(i, a)| {
            (
                a,
                Rect::new(
                    {
                        let target = left + i as i32 * step;
                        self.desktop_shell.dock_motion.map_or(target, |m| {
                            let old_index = if matches!(a, Action::Desktop(Applications)) {
                                m.from - 1
                            } else {
                                (i as i32).min(m.from - 1)
                            };
                            crate::launcher_space::mix(
                                (crate::WIDTH as i32 - m.from * step) / 2 + old_index * step,
                                target,
                                m.progress(now),
                            )
                        })
                    },
                    crate::HEIGHT as i32 - gen_desktop::windows::DESKTOP_DOCK_BOTTOM - 4 - step,
                    step,
                    step,
                ),
            )
        })
    }
    fn set_desktop_apps(&mut self, open: bool, now: u64) {
        let extent = self.desktop_apps_extent(now);
        let target = if open { 1024 } else { 0 };
        self.desktop_shell.apps = (!self.reduced_motion
            && self.navigation_spec().animation != crate::navigation::Animation::None
            && extent != target)
            .then(|| {
                crate::navigation::Motion::new(
                    extent,
                    target,
                    crate::navigation::Direction::Forward,
                    crate::navigation::Spec::new(
                        self.navigation_spec().animation,
                        if open { 280 } else { 220 },
                    ),
                    now,
                )
            });
    }
    pub(crate) fn desktop_navigate(&mut self, screen: Screen, now: u64) -> bool {
        if !layout::desktop::ENABLED {
            return false;
        }
        if screen.is_settings() {
            self.open_desktop_settings(screen, now);
            return true;
        }
        if screen == Screen::Widgets {
            self.open(Modal::Controls, now);
            return true;
        }
        if matches!(screen, Screen::Home | Screen::Applications) {
            if self.editing() {
                self.end_edit();
            }
            self.set_desktop_apps(screen == Screen::Applications, now);
            self.save_window();
            self.screen = screen;
            self.modal = None;
            self.press = None;
            self.workspace.motion = None;
            self.workspace.gesture = None;
            self.pager = pager::Pager::new();
            self.search.cancel();
            self.launcher.reset();
            self.clear_application_input();
            self.keyboard.blur();
            self.closing = false;
            self.changed(now, true);
            return true;
        }
        false
    }
    pub(crate) fn open_desktop_settings(&mut self, screen: Screen, now: u64) {
        let fresh = self.desktop_windows.owner.get(AppId::Settings).is_none();
        let hidden = self
            .desktop_windows
            .owner
            .get(AppId::Settings)
            .is_some_and(|w| w.minimized);
        self.cancel_transition(AppId::Settings);
        if fresh && self.desktop_windows.owner.windows().count() == gen_desktop::windows::CAPACITY {
            self.notify("Fermez une fenêtre avant d’en ouvrir une autre.", now);
            return;
        }
        self.save_window();
        self.set_desktop_apps(false, now);
        if self.desktop_shell.settings != screen {
            let old_screen = self.desktop_shell.settings;
            let state = &mut self.desktop_shell;
            if state.depth == state.history.len() {
                state.history.rotate_left(1);
                state.depth -= 1;
            }
            state.history[state.depth] = Some(state.settings);
            state.depth += 1;
            state.settings = screen;
            self.desktop_shell.settings_motion = (!self.reduced_motion
                && self.navigation_spec().animation != crate::navigation::Animation::None)
                .then(|| {
                    crate::navigation::Motion::new(
                        old_screen,
                        screen,
                        crate::navigation::Direction::Forward,
                        crate::navigation::Spec::new(crate::navigation::Animation::Fade, 160),
                        now,
                    )
                });
            self.list_scroll.set_offset(0, 0);
            self.prepare_settings_page(screen, now);
        }
        if fresh {
            let request = self
                .workspace
                .open(AppId::Settings, Rect::new(16, 16, 28, 28));
            if request.is_none() {
                return;
            }
            let mut launcher = self.launcher_return();
            launcher.destination.screen = Screen::Home;
            launcher.destination.modal = None;
            launcher.destination.search = false;
            if let Some(t) = self.workspace.tasks[0].as_mut() {
                t.ready = true;
                t.launcher = Some(launcher);
            }
            self.desktop_windows.owner.open(AppId::Settings);
            let w = self.desktop_windows.owner.work_area();
            let width = w.width.min(1040);
            let height = w.height.min(720);
            self.desktop_windows.owner.place(
                AppId::Settings,
                gen_desktop::windows::Bounds::new(
                    w.x + (w.width - width) / 2,
                    w.y + (w.height - height) / 2,
                    width,
                    height,
                ),
            );
        } else {
            self.desktop_windows.owner.focus(AppId::Settings);
        }
        self.advance_desktop_shell(now);
        self.clear_window_scene();
        self.screen = Screen::Home;
        self.modal = Some(Modal::Application(AppId::Settings));
        self.workspace.motion = None;
        self.workspace.gesture = None;
        self.search.cancel();
        self.launcher.reset();
        self.clear_application_input();
        self.keyboard.blur();
        self.closing = false;
        if hidden {
            self.desktop_windows.opening = Some((AppId::Settings, now));
        }
        self.system_changed();
    }
    pub(crate) fn desktop_settings_back(&mut self, now: u64) {
        if self.close_key_portfolio(now) {
            return;
        }
        if self.close_connection() {
            return;
        }
        if self.desktop_shell.depth > 0 {
            self.desktop_shell.depth -= 1;
            let screen = self.desktop_shell.history[self.desktop_shell.depth]
                .take()
                .unwrap_or(Screen::Settings);
            let old_screen = self.desktop_shell.settings;
            self.desktop_shell.settings_motion = (!self.reduced_motion
                && self.navigation_spec().animation != crate::navigation::Animation::None)
                .then(|| {
                    crate::navigation::Motion::new(
                        old_screen,
                        screen,
                        crate::navigation::Direction::Back,
                        crate::navigation::Spec::new(crate::navigation::Animation::Fade, 160),
                        now,
                    )
                });
            self.desktop_shell.settings = screen;
            self.list_scroll.set_offset(0, 0);
            self.prepare_settings_page(screen, now);
            self.keyboard.blur();
            self.system_changed();
        }
    }
    pub(crate) fn desktop_shell_hit(&self, x: i32, y: i32, now: u64) -> Option<Action> {
        if !self.desktop_root() {
            return None;
        }
        if y < layout::HEADER_HEIGHT && self.header_interactive() {
            if self.keyboard.focused()
                && self.query_active()
                && (!self.home_search_visible()
                    || self.desktop_header_search(now).details_alpha() > 0)
                && self.desktop_keyboard_button(now).contains(x, y)
            {
                return Some(Action::ToggleKeyboard);
            }
            let h = self.header_layout_at(now);
            if h.logo.inset(-6).contains(x, y) {
                return Some(Action::Desktop(DesktopAction::Overview));
            }
            if self.desktop_header_search(now).field.contains(x, y) && !self.search_visible() {
                return Some(Action::Search);
            }
            if self.modal != Some(Modal::Controls) {
                for (i, control) in self.desktop.shortcuts().iter().enumerate() {
                    if h.slot(i).contains(x, y) {
                        return control.map(Action::Control);
                    }
                }
            }
        }
        if matches!(
            self.modal,
            None | Some(Modal::Controls | Modal::Application(_))
        ) && let Some((a, _)) = self
            .desktop_dock_at(now)
            .find(|(a, r)| self.desktop_dock_alpha(*a, now) >= 128 && r.contains(x, y))
        {
            return Some(a);
        }
        if self.modal == Some(Modal::Application(AppId::Settings)) {
            let l = layout::settings::desktop(self);
            if self.settings_screen() != Screen::Settings && l.back.contains(x, y) {
                return Some(Action::DesktopSettingsBack);
            }
            for (i, (screen, _, _)) in layout::settings::SECTIONS.iter().enumerate() {
                if l.section(i).contains(x, y) {
                    return Some(Action::Navigate(*screen));
                }
            }
        }
        if self.screen == Screen::Applications
            && self.modal.is_none()
            && layout::desktop::work().contains(x, y)
            && !self.launcher_layout(now).content.inset(-16).contains(x, y)
        {
            return Some(Action::Desktop(DesktopAction::Applications));
        }
        None
    }
}

#[cfg(test)]
mod tests;

mod feedback;
