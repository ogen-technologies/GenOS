//! Transient launcher context, separate from app windows and permission screens.
use super::*;
use crate::{Rect, layout::app_menu::MenuLayout};
pub(super) const DURATION: u64 = 180;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppMenuAction {
    Open,
    Close,
    Privacy,
    Favorite,
    Uninstall,
    Folder,
}
impl AppMenuAction {
    const ALL: [Self; 6] = [
        Self::Open,
        Self::Close,
        Self::Privacy,
        Self::Favorite,
        Self::Folder,
        Self::Uninstall,
    ];
}
#[derive(Clone, Copy)]
struct Touch {
    x: i32,
    y: i32,
    initial: Option<AppMenuAction>,
    from_hold: bool,
    moved: bool,
    outside: bool,
}
pub(crate) struct AppMenu {
    pub anchor: Rect,
    pub keyboard_visible: bool,
    resume: bool,
    touch: Option<Touch>,
    pub highlighted: Option<AppMenuAction>,
}
impl UiState {
    pub fn app_menu_action(&self, index: usize) -> Option<AppMenuAction> {
        let Some(Modal::AppMenu(id)) = self.modal else {
            return None;
        };
        let app = self.catalog_item(id)?;
        AppMenuAction::ALL
            .into_iter()
            .filter(|action| match action {
                AppMenuAction::Open => app.available,
                AppMenuAction::Close => self.workspace.task(id).is_some(),
                // A privacy page also exists for system apps and apps with no
                // requested permissions. Browsing it never requires a grant.
                AppMenuAction::Privacy => true,
                AppMenuAction::Favorite | AppMenuAction::Folder => false,
                AppMenuAction::Uninstall => app.removable && self.secure_storage,
            })
            .nth(index)
    }
    pub fn app_menu_enabled(&self, action: AppMenuAction) -> bool {
        let Some(Modal::AppMenu(id)) = self.modal else {
            return false;
        };
        if !(0..AppMenuAction::ALL.len()).any(|i| self.app_menu_action(i) == Some(action)) {
            return false;
        }
        action != AppMenuAction::Favorite
            || self.desktop.favorite(id)
            || self.desktop.orbit().favorites().iter().flatten().count() < gen_desktop::orbit::SLOTS
    }
    pub fn app_menu_layout(&self) -> Option<MenuLayout> {
        let menu = self.app_menu.as_ref()?;
        matches!(self.modal, Some(Modal::AppMenu(_))).then(|| {
            MenuLayout::new(
                menu.anchor,
                (0..AppMenuAction::ALL.len())
                    .filter(|i| self.app_menu_action(*i).is_some())
                    .count(),
            )
        })
    }
    pub(super) fn open_app_menu(&mut self, id: AppId, now: u64, held: bool) {
        if self.modal.is_some()
            || self.screen.index().is_none()
            || self.catalog_item(id).is_none()
            || self.window_compositing()
        {
            return;
        }
        let press = self.press;
        let resume = press.is_some_and(|press| press.action == Some(Action::ResumeTask(id)));
        let anchor = if resume {
            self.open_task_placements(now)
                .find(|placement| placement.app == id)
                .map_or_else(|| self.launch_origin(id, now), |placement| placement.icon)
        } else {
            press.map_or_else(
                || self.launch_origin(id, now),
                |press| self.touched_launch_origin(id, press.x, press.y, now),
            )
        };
        let keyboard_visible = self.keyboard.visible();
        self.remember();
        self.keyboard.blur();
        self.modal = Some(Modal::AppMenu(id));
        self.closing = false;
        self.invalidate();
        self.app_menu = Some(AppMenu {
            anchor,
            keyboard_visible,
            resume,
            highlighted: None,
            touch: if held {
                press.map(|p| Touch {
                    x: p.x,
                    y: p.y,
                    initial: None,
                    from_hold: true,
                    moved: false,
                    outside: false,
                })
            } else {
                None
            },
        });
        self.motion_start = now;
        self.motion_until = if self.reduced_motion {
            now
        } else {
            now.saturating_add(DURATION)
        };
    }
    pub(super) fn menu_interacting(&self) -> bool {
        self.app_menu_layout().is_some()
            && self.app_menu.as_ref().is_some_and(|m| m.touch.is_some())
    }
    pub(super) fn cancel_menu_touch(&mut self) {
        if let Some(menu) = self.app_menu.as_mut() {
            menu.touch = None;
            menu.highlighted = None;
        }
    }
    pub(super) fn activate_menu(&mut self, action: AppMenuAction, now: u64) -> Option<Effect> {
        if !self.app_menu_enabled(action) || self.closing {
            return None;
        }
        let Some(Modal::AppMenu(id)) = self.modal else {
            return None;
        };
        self.cancel_menu_touch();
        if action == AppMenuAction::Folder {
            self.orbit_action(orbit::OrbitAction::Group(id), now);
            return None;
        }
        if action == AppMenuAction::Favorite {
            if self.desktop.toggle_favorite(id) {
                self.close(now);
            }
            return None;
        }
        // Context menus never become a back-stack destination for an app or a
        // confirmation. All security actions retain their existing supervisor.
        let origin = self.app_menu_layout().map(|menu| menu.icon);
        let resume = self.app_menu.as_ref().is_some_and(|menu| menu.resume);
        self.restore_parent(now);
        if action == AppMenuAction::Open {
            return if resume {
                self.resume_task(id, origin, now)
            } else {
                self.launch_window(id, origin, now)
            };
        }
        if action == AppMenuAction::Close {
            return self.close_task(id, now);
        }
        self.activate(
            match action {
                AppMenuAction::Privacy => Action::InspectApp(id),
                AppMenuAction::Uninstall => Action::Open(Modal::ConfirmUninstall(id)),
                AppMenuAction::Open
                | AppMenuAction::Close
                | AppMenuAction::Favorite
                | AppMenuAction::Folder => {
                    return None;
                }
            },
            now,
        )
    }
    pub(super) fn app_menu_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
    ) -> Option<Option<Effect>> {
        let layout = self.app_menu_layout()?;
        if self.closing {
            return Some(None);
        }
        if phase == Phase::Cancel {
            self.cancel_menu_touch();
            self.mark_dirty();
            return Some(None);
        }
        let over = layout.row_at(x, y).and_then(|i| self.app_menu_action(i));
        let over = over.filter(|a| self.app_menu_enabled(*a));
        let on_icon = layout::circle_hit(layout.icon, x, y);
        match phase {
            Phase::Down => {
                let initial = if on_icon {
                    Some(AppMenuAction::Open)
                } else {
                    over
                };
                let outside = (!layout.panel.contains(x, y) && !on_icon)
                    || layout::circle_hit(layout.close(), x, y);
                if let Some(menu) = self.app_menu.as_mut() {
                    menu.touch = Some(Touch {
                        x,
                        y,
                        initial,
                        from_hold: false,
                        moved: false,
                        outside,
                    });
                    menu.highlighted = over;
                }
            }
            Phase::Move => {
                if let Some(menu) = self.app_menu.as_mut()
                    && let Some(touch) = menu.touch.as_mut()
                {
                    touch.moved |= (x - touch.x).abs() > 10 || (y - touch.y).abs() > 10;
                    menu.highlighted = if touch.outside { None } else { over };
                }
            }
            Phase::Up => {
                let touch = self.app_menu.as_mut()?.touch.take();
                self.cancel_menu_touch();
                if let Some(touch) = touch {
                    let moved = touch.moved || (x - touch.x).abs() > 10 || (y - touch.y).abs() > 10;
                    if touch.outside {
                        if !moved {
                            self.close(now);
                        }
                    } else if touch.from_hold {
                        if moved && let Some(action) = over {
                            return Some(self.activate_menu(action, now));
                        }
                    } else {
                        let released = if on_icon {
                            Some(AppMenuAction::Open)
                        } else {
                            over
                        };
                        if released == touch.initial
                            && let Some(action) = released
                        {
                            return Some(self.activate_menu(action, now));
                        }
                    }
                }
            }
            Phase::Cancel => self.cancel_menu_touch(),
        }
        self.mark_dirty();
        Some(None)
    }
    pub(super) fn app_menu_key(&mut self, code: gen_hal::KeyCode, now: u64) -> Option<Effect> {
        use gen_hal::KeyCode;
        let current = self.app_menu.as_ref().and_then(|m| m.highlighted);
        if code == KeyCode::Enter {
            return current.and_then(|a| self.activate_menu(a, now));
        }
        if !matches!(code, KeyCode::Up | KeyCode::Down | KeyCode::Tab) {
            return None;
        }
        let count = (0..AppMenuAction::ALL.len())
            .filter(|i| self.app_menu_action(*i).is_some())
            .count();
        if count == 0 {
            return None;
        }
        let previous = (0..count).find(|i| self.app_menu_action(*i) == current);
        let mut index = match previous {
            Some(i) if code == KeyCode::Up => (i + count - 1) % count,
            Some(i) => (i + 1) % count,
            None => {
                if code == KeyCode::Up {
                    count - 1
                } else {
                    0
                }
            }
        };
        for _ in 0..count {
            if let Some(action) = self.app_menu_action(index)
                && self.app_menu_enabled(action)
            {
                if let Some(menu) = self.app_menu.as_mut() {
                    menu.highlighted = Some(action);
                }
                break;
            }
            index = if code == KeyCode::Up {
                (index + count - 1) % count
            } else {
                (index + 1) % count
            };
        }
        self.mark_dirty();
        None
    }
}
