//! Shared geometry: rendering and hit testing never maintain separate layouts.
use crate::{
    Rect,
    state::{Action, Modal, Screen, UiState},
};
use gen_desktop::{catalog::AppId, data::Field};
use gen_policy::{Mode, Resource};

pub mod action_center;
pub mod app_menu;
pub mod appearance;
pub mod calls;
pub mod desktop;
mod iris;
pub mod key_portfolio;
mod list;
pub mod lock_screen;
pub mod navigation;
pub mod orbit;
pub mod power;
pub mod privacy;
pub mod setup;
pub mod slider;
pub mod tasks;
pub mod widget_editor;
pub mod widgets;
use gen_shell::Shell;
pub use list::ListLayout;

pub fn back(ui: &UiState) -> Rect {
    navigation::back(navigation::page_row(ui.screen()), ui.handedness())
}
/// Vertical anchors in logical units. Controls retain their touch size as the
/// canvas grows; only content viewports and spacing consume the extra height.
pub const fn bottom(baseline_y: i32) -> i32 {
    crate::HEIGHT as i32 - (800 - baseline_y)
}
pub const CANVAS: Rect = Rect::new(0, 0, crate::WIDTH as i32, crate::HEIGHT as i32);
pub const CONTENT: Rect = Rect::new(
    0,
    HEADER_HEIGHT,
    crate::WIDTH as i32,
    crate::HEIGHT as i32 - HEADER_HEIGHT,
);
pub const PANEL: Rect = Rect::new(16, 168, 448, bottom(778) - 168);
pub const PAGE_INDICATOR_Y: i32 = bottom(690);
pub const HEADER_HEIGHT: i32 = if desktop::ENABLED {
    gen_desktop::windows::DESKTOP_HEADER_HEIGHT
} else {
    gen_app_contract::scene::viewport::SYSTEM_HEADER_HEIGHT as i32
};
pub const HEADER_CENTER_Y: i32 = 30;
pub const HEADER_TEXT_BASELINE: i32 = HEADER_CENTER_Y + 5;
pub const HEADER_LOGO: Rect = Rect::new(16, HEADER_CENTER_Y - 14, 28, 28);
pub const HEADER_BATTERY: Rect = Rect::new(132, HEADER_CENTER_Y - 6, 23, 12);
pub const HEADER_BATTERY_VALUE_X: i32 = 166;
pub const CENTER: Rect = Rect::new(184, crate::HEIGHT as i32 / 2 - 72, 112, 112);
pub mod application;
pub mod assistant_intent;
pub mod project_credentials;
pub mod project_review;
pub mod settings;
pub mod store;
pub const MOTION: Rect = appearance::MOTION;
pub const CONTRAST: Rect = appearance::CONTRAST;
pub fn navigation_choice(index: usize) -> Rect {
    appearance::navigation_choice(index)
}
pub const ADD_WIDGET: Rect = Rect::new(400, 104, 56, 56);
pub const STORE_REFRESH: Rect = Rect::new(328, 184, 44, 44);
pub const STORE_BACK: Rect = Rect::new(116, bottom(710), 48, 48);
pub const STORE_NEXT: Rect = Rect::new(316, bottom(710), 48, 48);
pub const UNLOCK_INPUT: Rect = Rect::new(36, 284, 408, 60);
pub fn notice(ui: &UiState, now: u64) -> Option<Rect> {
    if now >= ui.toast_until
        || ui.toast.is_empty()
        || (ui.modal == Some(Modal::Controls) && !ui.controls_expanded(now))
    {
        return None;
    }
    if ui.modal == Some(Modal::Controls) {
        return Some(ui.controls_layout(now).notice);
    }
    let y = if ui.search_visible() {
        66
    } else if ui.query_active() && ui.keyboard.visible() {
        crate::keyboard::layout::PANEL.y - 34
    } else if ui.modal.is_some() {
        bottom(760)
    } else if ui.screen == Screen::Home {
        // Reserve both bottom bars even when the task strip is empty. A
        // transient notice must not cover an icon or steal its next tap.
        ui.open_task_layout(now).viewport.y - 40
    } else {
        bottom(752)
    };
    Some(Rect::new(24, y, 432, 28))
}
pub fn header_slot(i: usize) -> Rect {
    Rect::new(244 + i as i32 * 44, 8, 44, 44)
}
pub fn control_pool(ui: &UiState, i: usize) -> Rect {
    ui.desktop.pool(i).map_or(Rect::new(0, 0, 0, 0), |control| {
        ui.control_rect(control, ui.last_frame)
    })
}
pub fn shortcut(ui: &UiState, i: usize, now: u64) -> Rect {
    let Some(control) = ui.desktop.shortcuts().get(i).copied().flatten() else {
        return Rect::new(0, 0, 0, 0);
    };
    if ui.modal == Some(Modal::Controls) {
        ui.control_rect(control, now)
    } else {
        ui.header_layout().slot(i)
    }
}
pub fn dock(i: usize) -> Rect {
    Rect::new(36 + i as i32 * 112, bottom(708), 72, 72)
}
pub const APPS_VIEWPORT: Rect = Rect::new(76, 174, 392, crate::HEIGHT as i32 - 198);
pub const APP_ROW_HEIGHT: i32 = 108;
pub const APP_COLUMNS: usize = if desktop::ENABLED { 6 } else { 4 };
pub fn app_grid(i: usize) -> Rect {
    crate::launcher_space::LauncherLayout::new(2048, 0).app(i, 0)
}
pub fn apps_scroll_max(count: usize) -> i32 {
    (count.div_ceil(APP_COLUMNS).min(4096) as i32 * APP_ROW_HEIGHT - APPS_VIEWPORT.h).max(0)
}
pub fn visible_apps(count: usize, scroll: i32) -> core::ops::Range<usize> {
    let scroll = scroll.clamp(0, apps_scroll_max(count)) as usize;
    let first = (scroll / APP_ROW_HEIGHT as usize * APP_COLUMNS).min(count);
    let end = ((scroll + APPS_VIEWPORT.h as usize).div_ceil(APP_ROW_HEIGHT as usize) * APP_COLUMNS)
        .min(count);
    first..end
}
pub fn app_cell(i: usize, scroll: i32) -> Rect {
    let r = app_grid(i);
    Rect::new(r.x - 14, r.y - scroll, 88, APP_ROW_HEIGHT)
}
pub const SEARCH_INPUT: Rect = Rect::new(36, CENTER.y + (CENTER.h - 60) / 2, 408, 60);
pub const SEARCH_CLOSE: Rect = Rect::new(
    SEARCH_INPUT.x + SEARCH_INPUT.w - 52,
    SEARCH_INPUT.y + 8,
    44,
    44,
);
pub const SEARCH_RESULTS: Rect = Rect::new(36, 216, 408, SEARCH_INPUT.y - 234);
pub fn search_result(i: usize, count: usize) -> Rect {
    Rect::new(
        (480 - count.min(3) as i32 * 128) / 2 + i as i32 * 128,
        SEARCH_INPUT.y - 120,
        128,
        102,
    )
}
pub fn search_suggestion(i: usize) -> Rect {
    Rect::new(36, SEARCH_RESULTS.y + i as i32 * 40, 408, 40)
}
pub fn search_text(lens: Rect, progress: i32) -> Rect {
    let icon = lens_icon(lens, progress);
    let x = icon.x + icon.w + 12;
    Rect::new(
        x,
        lens.y + (lens.h - crate::Font::Body.height()) / 2,
        (lens.x + lens.w - 64 - x).max(0),
        crate::Font::Body.height(),
    )
}
pub fn query_window(query: &gen_desktop::search::Query, width: i32) -> (usize, usize) {
    text_window(query, width)
}
pub fn text_cursor<const N: usize>(
    text: &gen_desktop::text::TextBuffer<N>,
    width: i32,
    x: i32,
) -> usize {
    let (start, end) = text_window(text, width);
    let mut cursor = start;
    for (i, ch) in text.as_str()[start..end].char_indices() {
        let right = start + i + ch.len_utf8();
        let before = crate::typography::width(&text.as_str()[start..start + i], crate::Font::Body);
        let after = crate::typography::width(&text.as_str()[start..right], crate::Font::Body);
        if x < (before + after) / 2 {
            break;
        }
        cursor = right;
    }
    cursor
}
pub fn text_window<const N: usize>(
    query: &gen_desktop::text::TextBuffer<N>,
    width: i32,
) -> (usize, usize) {
    text_window_font(query, width, crate::Font::Body)
}
pub fn text_window_font<const N: usize>(
    query: &gen_desktop::text::TextBuffer<N>,
    width: i32,
    font: crate::Font,
) -> (usize, usize) {
    let text = query.as_str();
    let mut start = 0;
    while start < query.cursor()
        && crate::typography::width(&text[start..query.cursor()], font) > width - 8
    {
        start += text[start..].chars().next().map_or(0, char::len_utf8);
    }
    let mut end = query.cursor();
    while let Some(ch) = text[end..].chars().next() {
        if crate::typography::width(&text[start..end + ch.len_utf8()], font) > width - 8 {
            break;
        }
        end += ch.len_utf8();
    }
    (start, end)
}
pub fn search_lens(progress: i32) -> Rect {
    let p = progress.clamp(0, 1024);
    let w = CENTER.w + ((SEARCH_INPUT.w - CENTER.w) * p / 2048) * 2;
    let h = CENTER.h + ((SEARCH_INPUT.h - CENTER.h) * p / 2048) * 2;
    Rect::new(
        CENTER.x + CENTER.w / 2 - w / 2,
        CENTER.y + CENTER.h / 2 - h / 2,
        w,
        h,
    )
}
pub fn lens_icon(r: Rect, progress: i32) -> Rect {
    let p = progress.clamp(0, 1024);
    let size = 44 - p * 20 / 1024;
    Rect::new(
        r.x + (r.w - size) / 2 * (1024 - p) / 1024 + 16 * p / 1024,
        r.y + (r.h - size) / 2,
        size,
        size,
    )
}
pub fn pool(i: usize) -> Rect {
    crate::controls_layout::grid(i)
}
pub const CONTROL_PRIVACY: Rect = Rect::new(24, bottom(672), 432, 48);
pub const CONTROL_BRIGHTNESS: Rect = Rect::new(24, bottom(612), 432, 48);
pub fn close(modal: Modal) -> Rect {
    match modal {
        Modal::Communication => Rect::new(crate::WIDTH as i32 - 132, 84, 48, 48),
        Modal::OrbitEditor => orbit::CLOSE,
        Modal::WidgetEditor(Some(_)) => {
            widget_editor::EditorLayout::new(crate::HEIGHT as i32, 1).close
        }
        Modal::Preferences => appearance::CLOSE,
        Modal::Application(_) => {
            application::AppLayout::new(crate::HEIGHT as i32, Default::default())
                .close(gen_desktop::Handedness::Right)
                .expect("default app titlebar")
        }
        Modal::Controls => Rect::new(0, 0, 0, 0),
        _ => Rect::new(404, 184, 44, 44),
    }
}
pub fn radial(i: usize, count: usize) -> Rect {
    let positions: &[(i32, i32)] = match count {
        1 => &[(0, -138)],
        2 => &[(-138, 0), (138, 0)],
        3 => &[(0, -138), (120, 69), (-120, 69)],
        4 => &[(0, -138), (138, 0), (0, 138), (-138, 0)],
        5 => &[(0, -138), (131, -43), (81, 112), (-81, 112), (-131, -43)],
        _ => &[
            (0, -138),
            (120, -69),
            (120, 69),
            (0, 138),
            (-120, 69),
            (-120, -69),
        ],
    };
    let (x, y) = positions[i.min(positions.len() - 1)];
    Rect::new(
        CENTER.x + CENTER.w / 2 + x - 32,
        CENTER.y + CENTER.h / 2 + y - 32,
        64,
        64,
    )
}
/// Canonical quarter-turn path, shared by composition and launch anchors.
/// Folding uses decreasing progress, never a mirrored geometry or icon spin.
pub fn radial_iris(i: usize, count: usize, progress: i32) -> Rect {
    iris::place(radial(i, count), progress)
}
pub fn circle_hit(r: Rect, x: i32, y: i32) -> bool {
    let dx = i64::from(x) - i64::from(r.x) - i64::from(r.w / 2);
    let dy = i64::from(y) - i64::from(r.y) - i64::from(r.h / 2);
    if dx.abs() > i64::from(r.w / 2) || dy.abs() > i64::from(r.h / 2) {
        return false;
    }
    dx * dx + dy * dy <= i64::from(r.w / 2).pow(2)
}
/// The stable full-size lens owns its whole circle, including a small touch
/// margin. Press feedback shrinks the drawing, never the interaction surface.
pub fn lens_hit(x: i32, y: i32) -> bool {
    circle_hit(CENTER.inset(-8), x, y)
}
pub const WIDGET_VIEWPORT: Rect = Rect::new(12, 174, 392, crate::HEIGHT as i32 - 198);
pub const WIDGET_ROW_HEIGHT: i32 = 202;
pub const WIDGET_HEIGHT: i32 = 190;
pub fn widget_scroll_max(board: &gen_desktop::widgets::Board) -> i32 {
    widgets::scroll_max(&board.plan(), WIDGET_VIEWPORT)
}
pub fn widget(cell: u8, span: u8, scroll: i32) -> Rect {
    crate::launcher_space::LauncherLayout::new(0, 0).widget(cell, span, scroll)
}
pub fn widget_cell_at(ui: &UiState, x: i32, y: i32) -> Option<u8> {
    widgets::cell_at(
        ui.launcher_layout(ui.last_frame),
        ui.widget_scroll_offset(),
        x,
        y,
    )
}
pub fn brightness(x: i32) -> u8 {
    crate::controls_layout::ControlsLayout::new(
        crate::launcher_space::LauncherLayout::new(1024, 0),
        1024,
    )
    .brightness_level(x)
}
pub fn brightness_x(level: u8) -> i32 {
    crate::controls_layout::ControlsLayout::new(
        crate::launcher_space::LauncherLayout::new(1024, 0),
        1024,
    )
    .brightness_x(level)
}
pub fn hit(ui: &UiState, shell: &Shell, x: i32, y: i32) -> Option<Action> {
    hit_at(ui, shell, x, y, ui.last_frame)
}
pub fn hit_at(ui: &UiState, shell: &Shell, x: i32, y: i32, now: u64) -> Option<Action> {
    if ui.public_calls_expanded()
        || calls::Layout::new(ui, now).surface.contains(x, y) && ui.public_calls_visible()
    {
        return calls::hit(ui, x, y, now);
    }
    if ui.session_covered() && ui.device_screen() != crate::DeviceScreen::Challenge {
        return None;
    }
    if ui.notification_banner_rect().contains(x, y)
        && let Some(entry) = ui.notification_banner(now)
    {
        return Some(Action::Notification(entry.token));
    }
    if let Some(action) = ui.notification_summary_hit(x, y, now) {
        return Some(action);
    }
    if !CANVAS.contains(x, y) {
        return None;
    }
    if ui.app_menu_layout().is_some() {
        return None;
    }
    if let Some(action) = ui.desktop_shell_hit(x, y, now) {
        return Some(action);
    }
    if desktop::ENABLED && ui.search_visible() {
        let l = ui.search_layout(now);
        if !ui.search_active() && l.field.contains(x, y) {
            return Some(Action::Search);
        }
        if ui.desktop_header_search(now).details_alpha() > 0 && l.close.contains(x, y) {
            return Some(Action::CloseSearch);
        }
        if l.field.contains(x, y) {
            return Some(Action::FocusSearch(x));
        }
        if ui.modal == Some(Modal::Controls)
            && ui.search_replaces_content()
            && l.results.contains(x, y)
        {
            let count = ui.local_search_count();
            for i in l.visible_results(count) {
                if l.result(i, count).contains(x, y) {
                    return ui.local_result_action(i);
                }
            }
        }
    }
    if ui.modal == Some(Modal::Unlock) {
        let l = ui.lock_layout(now);
        if l.progress == 0 {
            return None;
        }
        if l.surface.contains(x, y) {
            return Some(Action::FocusUnlock);
        }
        return circle_hit(l.submit, x, y).then_some(Action::Unlock);
    }
    if ui.modal == Some(Modal::Controls) {
        if !ui.controls_expanded(now) {
            return None;
        }
        if desktop::ENABLED
            && let Some(action) = ui.widget_hit(x, y, now)
        {
            return Some(action);
        }
        let l = ui.controls_layout(now);
        if circle_hit(l.notifications(), x, y) {
            return Some(Action::Open(Modal::Notifications));
        }
        for (r, action) in [(l.lock, Action::Lock(true)), (l.power, Action::PowerMenu)] {
            if circle_hit(r, x, y) {
                return Some(action);
            }
        }
        for control in gen_desktop::catalog::Control::ALL {
            if ui.hit_control(control, x, y, now) {
                return Some(Action::Control(control));
            }
        }
        if l.brightness.contains(x, y) {
            return Some(Action::Brightness(l.brightness_level(x)));
        }
        if l.privacy.contains(x, y) {
            return Some(Action::Control(gen_desktop::catalog::Control::Privacy));
        }
        return None;
    }
    if y < HEADER_HEIGHT && ui.header_visible() {
        if !ui.header_interactive() {
            return None;
        }
        for i in 0..ui.desktop.shortcuts().len() {
            if ui.modal != Some(Modal::Controls) && circle_hit(ui.header_layout().slot(i), x, y) {
                return ui.desktop.shortcuts()[i].map(Action::Control);
            }
        }
        // The header background and empty slots own no tap action. The gesture
        // recognizer alone opens the shade after a deliberate downward pull.
        return None;
    }
    if ui.search_visible() {
        let l = ui.search_layout(now);
        if l.expansion >= 512 && ui.search_context() == gen_desktop::search::SearchContext::Widgets
        {
            for i in 0..gen_desktop::widgets::tags::COMPLETIONS {
                if l.tag_completion(i).contains(x, y)
                    && let Some((_, action)) =
                        ui.widget_tag_choice(i, crate::search_layout::TagScope::Search)
                {
                    return Some(action);
                }
            }
        }
        if l.expansion >= 512 && circle_hit(l.close, x, y) {
            return Some(Action::CloseSearch);
        }
        if l.field.contains(x, y) {
            return Some(Action::FocusSearch(x));
        }
        if !ui.search_replaces_content() {
            return crate::views::launcher_composition::hit(ui, x, y, now);
        }
        if ui.modal == Some(Modal::Communication) {
            let launcher = ui.launcher_layout(now);
            for (index, tab) in gen_app_contract::communication::Tab::ALL
                .into_iter()
                .enumerate()
            {
                if launcher.communication_tab(index).contains(x, y) {
                    return Some(Action::Communication(tab));
                }
            }
        }
        if l.progress < 512 || !l.results.contains(x, y) {
            return None;
        }
        if let Some(gen_desktop::search::Response::Suggestions(items)) = ui.search.response() {
            for (i, item) in items.iter().enumerate() {
                if item.is_some() && l.suggestion(i).contains(x, y) {
                    return Some(Action::SearchSuggestion(i));
                }
            }
        } else if ui.search.response().is_none() {
            let count = ui.local_search_count();
            for i in l.visible_results(count) {
                if l.result(i, count).contains(x, y) {
                    return ui.local_result_action(i);
                }
            }
        }
        // Empty home space has no invisible action; it still owns page gestures.
        return None;
    }
    if desktop::ENABLED && ui.modal == Some(Modal::Application(AppId::Settings)) {
        return ui.settings_hit(shell, x, y, now);
    }
    if desktop::ENABLED && ui.screen == Screen::Home && ui.modal.is_none() {
        return None;
    }
    if let Some(modal) = ui.modal {
        let close_target = if modal == Modal::Communication {
            // The whole workspace, including its close affordance, follows
            // launcher geometry while opening/reversing.
            None
        } else if matches!(modal, Modal::Application(_)) {
            ui.application_layout().close(ui.handedness())
        } else if matches!(
            modal,
            Modal::Store | Modal::PackageReview | Modal::ConfirmUninstall(_)
        ) {
            Some(ui.store_layout().close)
        } else if modal == Modal::Notifications {
            Some(ui.notifications_back())
        } else if modal == Modal::OrbitEditor {
            Some(orbit::close(ui))
        } else {
            Some(close(modal))
        };
        if close_target.is_some_and(|r| circle_hit(r, x, y)) {
            return Some(Action::Close);
        }
        return match modal {
            Modal::Notifications => ui.notification_hit(x, y, now),
            Modal::Communication => crate::views::communication::hit(ui, x, y, now),
            Modal::OrbitEditor => orbit::hit(ui, x, y),
            Modal::Unlock => None,
            Modal::Preferences => {
                if let Some(action) = appearance::handedness_hit(x, y) {
                    Some(action)
                } else if let Some(action) = appearance::graphics_hit(x, y) {
                    Some(action)
                } else if MOTION.contains(x, y) && !ui.graphics_mode().minimal_motion() {
                    Some(Action::ReducedMotion)
                } else if CONTRAST.contains(x, y) {
                    Some(Action::Contrast)
                } else if ui.graphics_mode().optics()
                    && let Some(action) = appearance::hit(x, y, ui.desktop.glass_refraction())
                {
                    Some(action)
                } else {
                    crate::navigation::Animation::ALL
                        .into_iter()
                        .enumerate()
                        .find_map(|(i, animation)| {
                            circle_hit(navigation_choice(i), x, y)
                                .then_some(Action::NavigationAnimation(animation))
                        })
                }
            }
            Modal::InstalledApps => {
                if circle_hit(Rect::new(328, 184, 44, 44), x, y) {
                    return Some(Action::Store(gen_app_contract::store::Intent::Refresh));
                }
                ui.list_index(x, y)
                    .and_then(|i| ui.installed_app(i))
                    .map(Action::InspectApp)
            }
            Modal::ConfirmUninstall(id) => {
                let layout = ui.store_layout();
                if ui.catalog_item(id).is_some_and(|i| i.project) {
                    [false, true]
                        .into_iter()
                        .find(|erase| layout.project_remove_choice(*erase).contains(x, y))
                        .map(|erase| Action::UninstallProject(id, erase))
                } else {
                    circle_hit(layout.confirm_remove(), x, y).then_some(Action::Uninstall(id))
                }
            }
            Modal::AppFields(id) => {
                let index = ui.list_index(x, y)?;
                shell
                    .declared_fields()
                    .filter(|f| matches!(f, Field::Application(owner,_,_) if *owner == id))
                    .nth(index)
                    .map(|field| Action::Grant(field, !shell.widget_shared(field)))
            }
            Modal::Store => {
                let l = ui.store_layout();
                use gen_app_contract::store::Intent;
                if ui.store_busy {
                    return None;
                }
                if circle_hit(l.refresh, x, y) {
                    return Some(Action::Store(Intent::Refresh));
                }
                if ui.store_page > 0 && circle_hit(l.previous, x, y) {
                    return Some(Action::StorePrevious);
                }
                if ui.store_has_next() && circle_hit(l.next, x, y) {
                    return Some(Action::Store(Intent::Next));
                }
                for i in 0..l.rows {
                    let index = ui.store_page * l.rows + i;
                    if l.row(i).contains(x, y)
                        && ui.store.items.get(index).is_some_and(Option::is_some)
                    {
                        return Some(Action::Store(Intent::Select(index)));
                    }
                }
                None
            }
            Modal::PackageReview => {
                let l = ui.store_layout();
                if ui.store_busy {
                    return None;
                }
                use gen_app_contract::store::Intent;
                let Some(review) = ui.package_review.as_ref() else {
                    return if circle_hit(l.install, x, y) {
                        ui.store_detail_action(false)
                    } else if circle_hit(l.approve, x, y) {
                        ui.store_detail_action(true)
                    } else {
                        None
                    };
                };
                if !review.trusted && circle_hit(l.approve, x, y) {
                    Some(Action::Store(Intent::ApprovePublisher))
                } else if review.trusted && circle_hit(l.install, x, y) {
                    Some(Action::Store(Intent::Install))
                } else {
                    None
                }
            }
            Modal::Application(id) => {
                let bottom = ui.application_bottom(now);
                let area = ui.application_layout();
                if y < area.content.y || y >= bottom {
                    return None;
                }
                let offset = ui.application_offset(now);
                for node in ui.scene_nodes(id, ui.app_scene.as_ref()?).rev() {
                    let rect = area.rect(node, offset);
                    match node.kind {
                        kind if kind.circular() && circle_hit(rect, x, y) => {
                            return Some(Action::AppEvent(
                                id,
                                gen_app_contract::scene::AppEvent::Activate(node.id),
                            ));
                        }
                        kind if kind.input() && rect.contains(x, y) => {
                            return Some(Action::FocusApplication(node.id));
                        }
                        gen_app_contract::scene::NodeKind::Row
                        | gen_app_contract::scene::NodeKind::Canvas
                        | gen_app_contract::scene::NodeKind::Command
                            if rect.contains(x, y) =>
                        {
                            return Some(Action::AppEvent(
                                id,
                                gen_app_contract::scene::AppEvent::Activate(node.id),
                            ));
                        }
                        _ => {}
                    }
                }
                None
            }
            Modal::Controls => None,
            Modal::AppMenu(_) => None,
            Modal::WidgetEditor(None) => {
                let index = ui.list_index(x, y)?;
                Field::ALL
                    .into_iter()
                    .chain(shell.declared_fields())
                    .nth(index)
                    .map(Action::AddWidget)
            }
            Modal::WidgetEditor(Some(index)) => {
                let tags = ui.widget_tags_progress(now);
                if ui.widget_tags_editing() || tags > 0 {
                    return (ui.widget_tags_editing() && tags >= 512)
                        .then(|| widget_editor::TagsLayout::new(ui.handedness()).hit(ui, x, y))
                        .flatten();
                }
                let widget = ui.desktop.widgets().items().get(index).copied().flatten()?;
                widget_editor::EditorLayout::new(crate::HEIGHT as i32, widget.span)
                    .hit(widget, x, y)
            }
            Modal::DataSharing => {
                let index = ui.list_index(x, y)?;
                Field::ALL
                    .into_iter()
                    .chain(shell.declared_fields())
                    .nth(index)
                    .map(|field| Action::Grant(field, !shell.widget_shared(field)))
            }
            Modal::Account => {
                use gen_desktop::account::Profile;
                if Rect::new(36, 324, 408, 92).contains(x, y) {
                    Some(Action::Profile(Profile::LocalOnly))
                } else if Rect::new(36, 438, 408, 92).contains(x, y) {
                    Some(Action::Profile(Profile::CloudOptional))
                } else if circle_hit(Rect::new(208, 602, 64, 64), x, y) {
                    Some(Action::Connect)
                } else {
                    None
                }
            }
            Modal::Unavailable(_) => None,
        };
    }
    if ui.screen.index().is_none() && circle_hit(back(ui), x, y) {
        return Some(Action::Close);
    }
    if ui.screen.index().is_some() && !ui.search_visible() {
        return crate::views::launcher_composition::hit(ui, x, y, now);
    }
    match ui.screen {
        Screen::Home | Screen::Applications | Screen::Widgets => {}
        Screen::Settings | Screen::Setting(_) | Screen::DeviceSettings => {
            return ui.settings_hit(shell, x, y, now);
        }
        Screen::DeviceInfo => {}
        Screen::Privacy => return privacy::hit(ui, shell, x, y),
        Screen::Activity => {}
    }
    None
}
