//! One geometry contract for privacy painting, hit testing and scroll bounds.
use super::*;
use crate::PrivacyPage;

pub const fn x(local: i32) -> i32 {
    local + super::desktop::FORM_OFFSET_X
}

pub const HERO: Rect = Rect::new(x(24), 148, 432, 84);
pub const EMERGENCY: Rect = Rect::new(x(350), 80, 44, 44);
pub const ROW_HEIGHT: i32 = 76;
pub const MODES: [Mode; 4] = [Mode::Deny, Mode::Once, Mode::Foreground, Mode::Always];
pub const DURATIONS: [(u64, &str); 4] = [
    (0, "Sans limite"),
    (60, "1 min"),
    (600, "10 min"),
    (3600, "1 h"),
];
pub const INTEGRATIONS: Rect = Rect::new(x(396), 166, 48, 48);
pub const FIELDS: Rect = Rect::new(x(134), bottom(706), 56, 56);
pub const UNINSTALL: Rect = Rect::new(x(290), bottom(706), 56, 56);
pub fn connection_previous() -> Rect {
    Rect::new(x(24), bottom(710), 112, 48)
}
pub fn connection_next() -> Rect {
    Rect::new(x(344), bottom(710), 112, 48)
}
pub fn connection_refresh() -> Rect {
    Rect::new(x(184), bottom(710), 112, 48)
}

pub fn application_viewport(ui: &UiState, id: AppId) -> Rect {
    let has_actions = ui.catalog_item(id).is_some_and(|app| app.privacy_actions);
    Rect::new(
        x(24),
        270,
        432,
        bottom(if has_actions { 690 } else { 780 }) - 270,
    )
}
pub fn viewport(ui: &UiState) -> Rect {
    viewport_for(ui, ui.privacy_page())
}
pub(crate) fn viewport_for(ui: &UiState, page: PrivacyPage) -> Rect {
    let bottom = match page {
        PrivacyPage::Applications | PrivacyPage::System => bottom(780),
        PrivacyPage::Application(id) | PrivacyPage::Connections(id) => {
            return application_viewport(ui, id);
        }
        PrivacyPage::Permission(..) => 270,
    };
    Rect::new(x(24), 270, 432, (bottom - 270).max(0))
}
pub fn scroll_max(area: Rect, count: usize) -> i32 {
    (count.min(gen_app_contract::APP_CAPACITY) as i32 * ROW_HEIGHT - area.h).max(0)
}
pub fn visible(area: Rect, count: usize, scroll: i32) -> core::ops::Range<usize> {
    let offset = scroll.clamp(0, scroll_max(area, count));
    let first = (offset / ROW_HEIGHT) as usize;
    let end = ((offset + area.h).max(0) as usize).div_ceil(ROW_HEIGHT as usize);
    first.min(count)..end.min(count)
}
pub fn row(index: usize, scroll: i32) -> Rect {
    Rect::new(
        x(24),
        270 + index as i32 * ROW_HEIGHT - scroll,
        432,
        ROW_HEIGHT,
    )
}
pub fn mode(index: usize) -> Rect {
    Rect::new(x(24), 326 + index as i32 * 70, 432, 64)
}
pub fn duration(index: usize) -> Rect {
    Rect::new(x(44) + index as i32 * 104, 650, 80, 64)
}

pub fn hit(ui: &UiState, shell: &Shell, x: i32, y: i32) -> Option<Action> {
    let page = ui.privacy_page();
    if matches!(page, PrivacyPage::Applications | PrivacyPage::System)
        && circle_hit(EMERGENCY, x, y)
    {
        return Some(Action::Emergency);
    }
    match page {
        PrivacyPage::Applications if HERO.contains(x, y) => return Some(Action::PrivacySystem),
        PrivacyPage::System if HERO.contains(x, y) => {
            return Some(Action::Lock(!shell.policy().locked()));
        }
        PrivacyPage::Application(id) => {
            if circle_hit(INTEGRATIONS, x, y) {
                return Some(Action::Integrations(id));
            }
            let record = shell.applications().get(id)?;
            if record.manifest.fields.iter().any(Option::is_some) && circle_hit(FIELDS, x, y) {
                return Some(Action::Open(Modal::AppFields(id)));
            }
            if !record.builtin && circle_hit(UNINSTALL, x, y) {
                return Some(Action::Open(Modal::ConfirmUninstall(id)));
            }
        }
        PrivacyPage::Permission(id, resource) => {
            let record = shell.applications().get(id)?;
            if record.subject.is_none() || !record.manifest.permissions.contains(resource) {
                return None;
            }
            for (index, mode_value) in MODES.into_iter().enumerate() {
                if mode(index).contains(x, y) {
                    return Some(Action::AppRule {
                        id,
                        resource,
                        mode: mode_value,
                        seconds: ui.duration,
                    });
                }
            }
            for (index, (seconds, _)) in DURATIONS.into_iter().enumerate() {
                if duration(index).contains(x, y) {
                    return Some(Action::Duration(seconds));
                }
            }
            return None;
        }
        PrivacyPage::Connections(_) => {
            if ui.project_connections_busy() {
                return None;
            }
            let projection = ui.project_connections()?;
            let page = match projection.request.command {
                gen_app_contract::project_connections::Command::List { page } => page,
                _ => 0,
            };
            use crate::ProjectConnectionControl as C;
            if connection_refresh().contains(x, y) {
                return Some(Action::ProjectConnections(C::Refresh));
            }
            if page > 0 && connection_previous().contains(x, y) {
                return Some(Action::ProjectConnections(C::Previous));
            }
            if page + 1 < projection.page_count && connection_next().contains(x, y) {
                return Some(Action::ProjectConnections(C::Next));
            }
        }
        _ => {}
    }
    if !viewport(ui).contains(x, y) {
        return None;
    }
    let index = ((y - 270 + ui.privacy_scroll_offset()) / ROW_HEIGHT) as usize;
    match page {
        PrivacyPage::Applications => ui
            .privacy
            .order
            .get(index)
            .copied()
            .flatten()
            .map(Action::InspectApp),
        PrivacyPage::Application(id) => {
            let record = shell.applications().get(id)?;
            let project =
                !record.builtin && record.manifest.abi == gen_app_contract::PROJECT_ABI_VERSION;
            if project && index == 0 {
                return Some(Action::ProjectConnections(
                    crate::ProjectConnectionControl::Open(id),
                ));
            }
            record.subject?;
            Resource::ALL
                .into_iter()
                .filter(|r| record.manifest.permissions.contains(*r))
                .nth(index.checked_sub(usize::from(project))?)
                .map(|r| Action::InspectPermission(id, r))
        }
        PrivacyPage::System => Resource::ALL.get(index).map(|&resource| Action::Kill {
            resource,
            enabled: !shell.policy().killed(resource),
        }),
        PrivacyPage::Connections(_) => ui
            .project_connections()?
            .items
            .get(index)?
            .as_ref()
            .filter(|entry| entry.credential.is_some())
            .map(|entry| {
                Action::ProjectConnections(crate::ProjectConnectionControl::Configure(
                    entry.connection,
                ))
            }),
        _ => None,
    }
}
