//! One geometry for settings rows, scrolling, discovery and pointer targets.
use super::slider::SliderLayout;
use crate::{
    Action, Rect, Screen, UiState,
    settings::{ENTRIES, Kind, SettingsPage, Slider},
};

use super::desktop::{BODY_LEFT, BODY_WIDTH, body};
pub const SEARCH: Rect = body(156, 52);
pub const CLEAR: Rect = Rect::new(BODY_LEFT + BODY_WIDTH - 48, 158, 46, 48);
pub const ROW_HEIGHT: i32 = 64;
pub const GROUP_HEIGHT: i32 = 28;

pub fn searchable(screen: Screen) -> bool {
    matches!(
        screen,
        Screen::Settings | Screen::Setting(SettingsPage::TimeZone)
    )
}
pub fn viewport(ui: &UiState, screen: Screen, now: u64) -> Rect {
    if crate::layout::desktop::ENABLED {
        let l = desktop(ui);
        let top = if searchable(screen) {
            l.search.y + l.search.h + 16
        } else {
            l.status.y + l.status.h + 12
        };
        let mut bottom = l.content.y + l.content.h - 12;
        if ui.settings_searching()
            || ui.connectivity_editing()
            || ui.key_portfolio_editing()
            || ui.assistant_intent_editing()
        {
            let keyboard = crate::keyboard::layout::PANEL.y - 12;
            bottom -= (bottom - keyboard).max(0) * ui.keyboard.progress(now) / 1024;
        }
        return Rect::new(l.content.x, top, l.content.w, (bottom - top).max(0));
    }
    let top = if searchable(screen) { 220 } else { 152 };
    let bottom = crate::HEIGHT as i32 - 24;
    let progress = if searchable(screen) && ui.settings_searching()
        || ui.connectivity_editing()
        || ui.key_portfolio_editing()
        || ui.assistant_intent_editing()
    {
        ui.keyboard.progress(now)
    } else {
        0
    };
    let bottom = bottom - (bottom - crate::keyboard::layout::PANEL.y + 12) * progress / 1024;
    body(top, (bottom - top).max(88))
}
#[derive(Clone, Copy)]
pub struct Row {
    pub index: usize,
    pub rect: Rect,
    pub first: bool,
    pub last: bool,
    pub heading_y: i32,
    pub group: Rect,
}
pub struct Rows {
    screen: Screen,
    index: usize,
    y: i32,
    x: i32,
    width: i32,
}
pub fn rows(screen: Screen, y: i32) -> Rows {
    Rows {
        screen,
        index: 0,
        y,
        x: BODY_LEFT,
        width: BODY_WIDTH,
    }
}
fn height(kind: Kind) -> i32 {
    if matches!(kind, Kind::Preview) {
        return 172;
    }
    if matches!(kind, Kind::Account | Kind::Slider(_)) {
        96
    } else {
        ROW_HEIGHT
    }
}
impl Iterator for Rows {
    type Item = Row;
    fn next(&mut self) -> Option<Row> {
        let page = self.screen.settings_page();
        while let Some(e) = ENTRIES.get(self.index) {
            let index = self.index;
            self.index += 1;
            if e.page != page {
                continue;
            }
            let prev = ENTRIES[..index].iter().rev().find(|e| e.page == page);
            let next = ENTRIES[self.index..].iter().find(|e| e.page == page);
            let first = prev.is_none_or(|p| {
                p.group != e.group || matches!(p.kind, Kind::Account | Kind::Preview)
            }) || matches!(e.kind, Kind::Preview);
            let last = next.is_none_or(|n| n.group != e.group)
                || matches!(e.kind, Kind::Account | Kind::Preview);
            let heading_y = self.y;
            if first && !e.group.0.is_empty() {
                self.y += GROUP_HEIGHT;
            }
            let r = Rect::new(self.x, self.y, self.width, height(e.kind));
            let mut group_height = r.h;
            if first && !last {
                for n in ENTRIES[self.index..].iter().filter(|e| e.page == page) {
                    if n.group != e.group {
                        break;
                    }
                    group_height += height(n.kind);
                }
            }
            self.y += r.h + if last { 12 } else { 0 };
            return Some(Row {
                index,
                rect: r,
                first,
                last,
                heading_y,
                group: Rect::new(r.x, r.y, r.w, group_height),
            });
        }
        None
    }
}
pub fn static_height(screen: Screen) -> i32 {
    rows(screen, 0)
        .last()
        .map_or(0, |r| r.rect.y + r.rect.h + 12)
}
pub fn slider(row: Rect, kind: Slider) -> SliderLayout {
    SliderLayout::new(
        Rect::new(row.x + 28, row.y + 68, row.w - 56, 4),
        if kind == Slider::Brightness { 35 } else { 0 },
        kind.maximum(),
    )
}

impl UiState {
    pub fn settings_entries(&self, now: u64) -> impl Iterator<Item = (&'static str, Rect)> + '_ {
        rows_for(
            self,
            self.settings_screen(),
            self.settings_viewport(now).y - self.list_scroll_offset(),
        )
        .filter(|_| {
            self.settings_screen().is_settings()
                && !self.settings_blocked()
                && !self.settings_search_results()
        })
        .map(|r| (ENTRIES[r.index].key, r.rect))
    }
    pub fn settings_viewport(&self, now: u64) -> Rect {
        viewport(self, self.settings_screen(), now)
    }
    pub(crate) fn settings_dynamic_count(&self, screen: Screen) -> usize {
        if screen == Screen::Settings && self.settings_has_query() {
            return self.settings_result_count();
        }
        match screen.settings_page() {
            Some(
                SettingsPage::Wifi
                | SettingsPage::Bluetooth
                | SettingsPage::Usb
                | SettingsPage::Cellular,
            ) => self.connectivity_row_count(screen),
            Some(SettingsPage::TimeZone) => self.system.zones.len(),
            Some(SettingsPage::Applications) => self.app_count(),
            Some(SettingsPage::KeyPortfolio) => self.key_portfolio_rows(),
            Some(SettingsPage::WidgetData) => {
                gen_desktop::data::Field::COUNT + self.settings_field_count()
            }
            _ => 0,
        }
    }
    pub(crate) fn settings_content_height(&self, screen: Screen) -> i32 {
        if self.assistant_intent_visible() {
            return super::assistant_intent::layout(
                self,
                Rect::new(0, 0, viewport(self, screen, self.last_frame).w, 0),
                0,
            )
            .height;
        }
        let count = self.settings_dynamic_count(screen) as i32;
        if screen == Screen::Settings && self.settings_has_query()
            || screen.settings_page() == Some(SettingsPage::TimeZone)
        {
            return count * ROW_HEIGHT;
        }
        static_height(screen)
            + if count > 0 {
                GROUP_HEIGHT + count * ROW_HEIGHT
            } else {
                0
            }
    }
    /// Unclipped target, so diagnostics/tests can scroll before interacting.
    pub fn settings_entry_target(&self, key: &str, now: u64) -> Option<Rect> {
        if !self.settings_screen().is_settings() || self.settings_search_results() {
            return None;
        }
        rows_for(
            self,
            self.settings_screen(),
            self.settings_viewport(now).y - self.list_scroll_offset(),
        )
        .find(|r| ENTRIES[r.index].key == key)
        .map(|r| r.rect)
    }
    pub fn settings_slider(&self, kind: Slider, now: u64) -> Option<SliderLayout> {
        let key = kind.key();
        self.settings_entry_target(key, now)
            .map(|r| slider(r, kind))
    }
    pub(crate) fn settings_hit(
        &self,
        shell: &gen_shell::Shell,
        x: i32,
        y: i32,
        now: u64,
    ) -> Option<Action> {
        if searchable(self.settings_screen()) && search(self).contains(x, y) {
            return Some(
                if !self.settings_query().is_empty() && clear(self).contains(x, y) {
                    Action::SettingsClear
                } else {
                    Action::SettingsFocus
                },
            );
        }
        let area = self.settings_viewport(now);
        if !area.contains(x, y) {
            return None;
        }
        let origin = area.y - self.list_scroll_offset();
        if self.assistant_intent_visible() {
            return super::assistant_intent::hit(self, x, y, now);
        }
        if self.settings_screen() == Screen::Settings && self.settings_search_results() {
            let index = ((y - origin) / ROW_HEIGHT) as usize;
            return (index < self.settings_result_count()).then_some(Action::SettingsResult(index));
        }
        for row in rows_for(self, self.settings_screen(), origin) {
            if !row.rect.contains(x, y) {
                continue;
            }
            if let Kind::Slider(kind) = ENTRIES[row.index].kind {
                let s = slider(row.rect, kind);
                return s
                    .track
                    .inset(-20)
                    .contains(x, y)
                    .then_some(Action::SettingsSlider(
                        kind,
                        s.pressed_value(x, y, self.settings_slider_value(kind)),
                    ));
            }
            return self.settings_entry_action(row.index, shell);
        }
        let start = if self.settings_screen().settings_page() == Some(SettingsPage::TimeZone) {
            0
        } else {
            static_height(self.settings_screen()) + GROUP_HEIGHT
        };
        let (weight, shift) = if Self::connectivity_page(self.settings_screen()) {
            self.connectivity_pose(now)
        } else if self.settings_screen().settings_page() == Some(SettingsPage::KeyPortfolio) {
            self.key_portfolio_pose(now)
        } else {
            (1024, 0)
        };
        if weight < 512 {
            return None;
        }
        let relative = y - origin - start - shift;
        if relative < 0 {
            return None;
        }
        let index = (relative / ROW_HEIGHT) as usize;
        if index >= self.settings_dynamic_count(self.settings_screen()) {
            return None;
        }
        match self.settings_screen().settings_page()? {
            SettingsPage::Wifi
            | SettingsPage::Bluetooth
            | SettingsPage::Usb
            | SettingsPage::Cellular => self
                .connectivity_row(self.settings_screen(), index)
                .and_then(|r| r.action),
            SettingsPage::Applications => self.installed_app(index).map(Action::InspectApp),
            SettingsPage::KeyPortfolio => self
                .key_portfolio_row(index)
                .and_then(|r| r.control)
                .map(Action::KeyPortfolio),
            SettingsPage::TimeZone if self.settings_ui.pending.is_none() => {
                self.system.zones.get(index).map(|z| {
                    Action::SystemPreference(crate::settings::SystemPreference::TimeZone(z))
                })
            }
            SettingsPage::WidgetData => gen_desktop::data::Field::ALL
                .into_iter()
                .chain(shell.declared_fields())
                .nth(index)
                .map(|field| Action::Grant(field, !shell.widget_shared(field))),
            _ => None,
        }
    }

    /// Shared row geometry for diagnostics and accessibility; identity does not
    /// depend on the current index in an asynchronously refreshed scan list.
    pub fn connectivity_target(
        &self,
        control: crate::connectivity::Control,
        now: u64,
    ) -> Option<Rect> {
        if !Self::connectivity_page(self.settings_screen()) || self.settings_blocked() {
            return None;
        }
        let start = self.settings_viewport(now).y - self.list_scroll_offset()
            + static_height(self.settings_screen())
            + GROUP_HEIGHT
            + self.connectivity_pose(now).1;
        (0..self.connectivity_row_count(self.settings_screen()))
            .find(|i| {
                self.connectivity_row(self.settings_screen(), *i)
                    .is_some_and(|r| r.action == Some(Action::Connectivity(control)))
            })
            .map(|i| body_for(self, start + i as i32 * ROW_HEIGHT, ROW_HEIGHT))
    }
}

/// Trusted host window geometry: every settings page and its hit tests borrow
/// this viewport; no screen-sized render target or duplicate settings service.
pub const SECTIONS: [(Screen, &str, crate::icons::Icon); 9] = [
    (Screen::Settings, "Paramètres", crate::icons::Icon::Settings),
    (
        Screen::Setting(SettingsPage::Connections),
        "Connexions",
        crate::icons::Icon::Wifi,
    ),
    (
        Screen::Setting(SettingsPage::General),
        "Système",
        crate::icons::Icon::Grid,
    ),
    (
        Screen::Setting(SettingsPage::Display),
        "Personnalisation",
        crate::icons::Icon::Sun,
    ),
    (
        Screen::Setting(SettingsPage::Accessibility),
        "Accessibilité",
        crate::icons::Icon::People,
    ),
    (
        Screen::Setting(SettingsPage::Battery),
        "Énergie",
        crate::icons::Icon::Leaf,
    ),
    (
        Screen::Setting(SettingsPage::Security),
        "Sécurité",
        crate::icons::Icon::Shield,
    ),
    (
        Screen::Setting(SettingsPage::Applications),
        "Applications",
        crate::icons::Icon::Grid,
    ),
    (
        Screen::Setting(SettingsPage::KeyPortfolio),
        "Portefeuille de clés",
        crate::icons::Icon::Cloud,
    ),
];
#[derive(Clone, Copy)]
pub struct DesktopSettingsLayout {
    pub sidebar: Rect,
    pub content: Rect,
    pub heading: Rect,
    pub status: Rect,
    pub search: Rect,
    pub back: Rect,
}
impl DesktopSettingsLayout {
    pub fn section(self, index: usize) -> Rect {
        let pitch = ((self.sidebar.h - 16) / SECTIONS.len() as i32).clamp(28, 44);
        Rect::new(
            self.sidebar.x + 8,
            self.sidebar.y + 8 + index as i32 * pitch,
            self.sidebar.w - 16,
            pitch - 4,
        )
    }
}
pub fn desktop(ui: &UiState) -> DesktopSettingsLayout {
    let b = ui
        .desktop_visual_bounds(gen_app_contract::AppId::Settings)
        .map(crate::state::desktop_windows::rect)
        .unwrap_or(crate::layout::desktop::work());
    let client = Rect::new(
        b.x + 8,
        b.y + gen_desktop::windows::DESKTOP_TITLEBAR_HEIGHT,
        b.w - 16,
        b.h - gen_desktop::windows::DESKTOP_TITLEBAR_HEIGHT - 8,
    );
    let sidebar = Rect::new(
        client.x,
        client.y,
        if client.w >= 760 { 224 } else { 56 },
        client.h,
    );
    let content = Rect::new(
        sidebar.x + sidebar.w + 24,
        client.y,
        client.w - sidebar.w - 48,
        client.h,
    );
    let row = Rect::new(content.x, content.y + 4, content.w, 44);
    DesktopSettingsLayout {
        sidebar,
        content,
        heading: super::navigation::title(row, ui.handedness()),
        status: Rect::new(content.x, client.y + 52, content.w, 18),
        search: Rect::new(content.x, client.y + 80, content.w, 48),
        back: super::navigation::back(row, ui.handedness()),
    }
}
pub fn search(ui: &UiState) -> Rect {
    if crate::layout::desktop::ENABLED {
        desktop(ui).search
    } else {
        SEARCH
    }
}
pub fn clear(ui: &UiState) -> Rect {
    let r = search(ui);
    Rect::new(r.x + r.w - 48, r.y + 2, 46, r.h - 4)
}
pub fn body_for(ui: &UiState, y: i32, height: i32) -> Rect {
    if crate::layout::desktop::ENABLED {
        let r = desktop(ui).content;
        Rect::new(r.x, y, r.w, height)
    } else {
        body(y, height)
    }
}
pub fn rows_for(ui: &UiState, screen: Screen, y: i32) -> Rows {
    let mut rows = rows(screen, y);
    let r = body_for(ui, y, 0);
    rows.x = r.x;
    rows.width = r.w;
    rows
}

pub fn section_for(screen: Screen) -> Screen {
    use SettingsPage::*;
    match screen.settings_page() {
        None => Screen::Settings,
        Some(Connections | Wifi | Bluetooth | Usb | Cellular) => Connections.screen(),
        Some(General | Language | Keyboard | DateTime | TimeZone | Storage | About) => {
            General.screen()
        }
        Some(Display | Graphics | Navigation | Glass | Wallpaper | Color) => Display.screen(),
        Some(Accessibility | Handedness) => Accessibility.screen(),
        Some(Battery) => Battery.screen(),
        Some(Security | AutoLock | Privacy) => Security.screen(),
        Some(Applications | WidgetData) => Applications.screen(),
        Some(KeyPortfolio) => KeyPortfolio.screen(),
        Some(Assistant) => Screen::Settings,
    }
}
