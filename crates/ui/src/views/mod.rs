//! Desktop composition. Every application/action icon has a circular surface;
//! glass rectangles group information, while the header remains transparent.
use crate::{
    Canvas, Font, Rect,
    components::*,
    icons::{self, Icon},
    layout,
    materials::Material,
    security_views,
    state::{Action, DragItem, Modal, Screen, UiState},
    theme::*,
};
use gen_desktop::{
    account::Profile,
    catalog::{AppId, Control},
    data::{DataError, Field, Value},
    widgets::{Accent, Presentation},
};
use gen_shell::Shell;

/// One identity path for every app surface, including compact folder previews.
pub(crate) fn application_icon(
    c: &mut Canvas<'_>,
    ui: &UiState,
    r: Rect,
    id: AppId,
    pressed: bool,
    backdrop: Option<crate::Backdrop<'_>>,
) {
    if let Some(icons) = ui.application_icons(id) {
        crate::app_icons::draw_svg(
            c,
            r,
            icons.for_scheme(crate::theme::COLOR_SCHEME),
            crate::app_icons::Appearance {
                pressed,
                high_contrast: ui.high_contrast,
                refraction: c.material_refraction(),
            },
            backdrop,
        );
        return;
    }
    crate::app_icons::draw_on(
        c,
        r,
        crate::app_icons::Identity::resolve(
            id,
            ui.catalog_item(id).map_or(MINT, |item| item.color),
        ),
        crate::app_icons::Appearance {
            pressed,
            high_contrast: ui.high_contrast,
            refraction: c.material_refraction(),
        },
        backdrop,
    );
}
fn control_icon(control: Control) -> Icon {
    match control {
        Control::Wifi => Icon::Wifi,
        Control::Bluetooth => Icon::Bluetooth,
        Control::Location => Icon::Pin,
        Control::Camera => Icon::Camera,
        Control::Microphone => Icon::Mic,
        Control::Usb => Icon::Usb,
        Control::Lock => Icon::Lock,
        Control::Motion => Icon::Motion,
        Control::Contrast => Icon::Sun,
        Control::Privacy => Icon::Shield,
        Control::Activity => Icon::Activity,
        Control::Settings => Icon::Settings,
        Control::EnergySaver => Icon::Leaf,
    }
}
fn control_state(ui: &UiState, shell: &Shell, control: Control) -> (u32, bool, &'static str) {
    let resources = control.resources();
    if !resources.is_empty() {
        if resources.iter().all(|r| shell.policy().killed(*r)) {
            (RED, true, ui.tr("Bloqué"))
        } else if resources.iter().any(|r| shell.policy().killed(*r)) {
            (AMBER, true, ui.tr("Partiel"))
        } else {
            (MINT, false, ui.tr("Non bloqué"))
        }
    } else {
        match control {
            Control::EnergySaver => (
                MINT,
                ui.energy_saver(),
                if ui.energy_saver() {
                    ui.tr("Activée")
                } else {
                    ui.tr("Désactivée")
                },
            ),
            Control::Lock => (
                LAVENDER,
                shell.policy().locked(),
                if shell.policy().locked() {
                    ui.tr("Fermée")
                } else {
                    ui.tr("Ouverte")
                },
            ),
            Control::Motion => (
                MINT,
                !ui.reduced_motion,
                if ui.reduced_motion {
                    ui.tr("Réduites")
                } else {
                    ui.tr("Activées")
                },
            ),
            Control::Contrast => (
                LAVENDER,
                !ui.high_contrast,
                if ui.high_contrast {
                    ui.tr("Renforcé")
                } else {
                    ui.tr("Verre")
                },
            ),
            Control::Activity => (LAVENDER, false, ui.tr("Consulter")),
            _ => (SECONDARY, false, ui.tr("Ouvrir")),
        }
    }
}
fn field_icon(field: Field) -> Icon {
    match field {
        Field::Uptime => Icon::Sun,
        Field::Accesses => Icon::Shield,
        Field::Decisions => Icon::Activity,
        Field::NotePreview | Field::NoteCount => Icon::Note,
        Field::AtlasStatus => Icon::Compass,
        Field::CaptureStatus => Icon::Camera,
        Field::Application(..) => Icon::Grid,
    }
}
fn accent(a: Accent) -> u32 {
    match a {
        Accent::Mint => MINT,
        Accent::Lavender => LAVENDER,
        Accent::Amber => AMBER,
    }
}
pub fn chrome(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    backdrop: crate::Backdrop<'_>,
) {
    let opacity = c.opacity;
    let original_clip = c.clip();
    if ui.terminal_fullscreen() {
        return;
    }
    let header_alpha = ui.header_opacity(now);
    if header_alpha > 0 {
        c.opacity = (u16::from(opacity) * u16::from(header_alpha) / 255) as u8;
        header::header_at(c, ui, shell, now, backdrop);
        c.opacity = opacity;
    }
    if layout::desktop::ENABLED {
        desktop_shell::dock(c, ui, now, backdrop);
        desktop_shell::hint(c, ui, now);
        if ui.home_search_visible() {
            search::inline(c, ui, shell, now, backdrop);
        }
    } else {
        tasks::indicator(c, ui, now);
    }
    if !ui.window_compositing() && (ui.modal.is_none() || ui.modal == Some(Modal::Controls)) {
        if ui.modal == Some(Modal::Controls) {
            let edge = layout::HEADER_HEIGHT + ui.controls_extent(now);
            c.set_clip(original_clip.intersection(Rect::new(
                0,
                edge,
                crate::WIDTH as i32,
                crate::HEIGHT as i32 - edge,
            )));
        }
        page_indicator(c, ui);
        c.set_clip(original_clip);
    }
    if let Some(r) = layout::notice(ui, now) {
        Material::Notice.paint(c, r, 14, Some(backdrop), ui.high_contrast);
        centered_fitted(c, r, ui.toast, Font::Small, INK);
    }
    if let Some(drag) = ui.drag {
        let icon = match drag.item {
            DragItem::Control(control) => control_icon(control),
            DragItem::Widget(_) => Icon::Grid,
        };
        Material::Overlay.paint(
            c,
            Rect::new(drag.x - 32, drag.y - 32, 64, 64),
            32,
            Some(backdrop),
            ui.high_contrast,
        );
        round_button(
            c,
            Rect::new(drag.x - 28, drag.y - 28, 56, 56),
            icon,
            MINT,
            true,
        );
    }
    notification_banner(c, ui, now, backdrop);
    action_center::draw(c, ui, backdrop, now);
    project_review::draw(c, ui, backdrop, now);
    project_credentials::draw(c, ui, backdrop, now);
    calls::draw(c, ui, now, backdrop);
    let alpha = ui.system.handoff_alpha(now);
    if alpha > 0 {
        c.round_rect(layout::CANVAS, 0, DEEP, alpha);
    }
}
pub(crate) fn page_indicator(c: &mut Canvas<'_>, ui: &UiState) {
    if !ui.home_search_visible() {
        page_indicator_at(c, ui.screen);
    }
}
pub(crate) fn page_indicator_at(_c: &mut Canvas<'_>, _screen: Screen) {}
pub(crate) fn title(c: &mut Canvas<'_>, ui: &UiState, name: &str) {
    let r = layout::navigation::title(layout::navigation::PAGE_ROW, ui.handedness());
    fitted(c, r.x, r.y + 10, r.w, name, Font::Heading, INK);
}
pub fn page(
    c: &mut Canvas<'_>,
    screen: Screen,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    page_at(
        c,
        crate::navigation::Route {
            screen,
            privacy: ui.privacy_page(),
            scroll: if screen == Screen::Privacy {
                ui.privacy_scroll_offset()
            } else {
                ui.list_scroll_offset()
            },
        },
        ui,
        shell,
        now,
        b,
    );
}
pub(crate) fn page_at(
    c: &mut Canvas<'_>,
    route: crate::navigation::Route,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    let screen = route.screen;
    if screen.index().is_none() {
        Material::Window.paint(c, layout::CANVAS, 0, None, ui.high_contrast);
    }
    match screen {
        Screen::Home | Screen::Applications | Screen::Widgets => {
            launcher_composition::draw_position(
                c,
                ui,
                shell,
                now,
                b,
                screen.index().unwrap_or(1) * 1024,
            )
        }
        Screen::Settings | Screen::Setting(_) | Screen::DeviceSettings => {
            settings::settings(c, ui, shell, now, screen, route.scroll)
        }
        Screen::DeviceInfo => device_info::draw(c, ui),
        Screen::Privacy => privacy::privacy(c, ui, shell, now, route),
        Screen::Activity => security_views::activity(c, ui, shell, route.scroll),
    }
    if screen.index().is_none() {
        back_button(c, layout::back(ui), false);
    }
}

mod control_center;
mod navigation;
pub(crate) use navigation::navigation_pages;
mod action_center;
mod app_menu;
pub(crate) mod application;
mod assistant_intent;
mod header;
pub(crate) mod keyboard;
mod launcher;
pub(crate) mod launcher_composition;
pub(crate) mod open_tasks;
mod project_credentials;
mod project_review;
pub(crate) use launcher_composition::draw as launcher_composition;
pub(crate) mod communication;
pub(crate) mod communication_history;
mod communication_mms;
mod connectivity;
mod library;
mod lists;
mod orbit;
mod panels;
mod privacy;
pub(crate) mod search;
mod settings;
mod widget_editor;
mod widgets;
pub use panels::modal;
pub(crate) fn covered_panel(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    if ui.window_mode() == gen_desktop::windows::Mode::Windowed
        && matches!(ui.covered_modal(), Some(Modal::Application(_)))
    {
        desktop_windows::draw(c, ui, shell, now, b, b);
        return;
    }
    if ui.covered_modal() == Some(Modal::Communication) {
        return;
    }
    if let Some(modal) = ui.covered_modal() {
        panels::modal_content(c, ui, shell, Some(modal), now, b);
    }
}

pub fn inline_keyboard(c: &mut Canvas<'_>, ui: &UiState, now: u64, b: crate::Backdrop<'_>) {
    if (ui.settings_searching() || ui.connectivity_editing()) && ui.keyboard.focused() {
        keyboard::on_surface(c, ui, now, None);
    } else if (ui.search_visible() || ui.widget_tags_editor().is_some()) && ui.keyboard.focused() {
        keyboard::keyboard(c, ui, now, b);
    }
}

mod desktop_shell;
pub(crate) mod desktop_windows;
mod device_info;
mod lock_screen;
mod power;
mod setup;
mod tasks;
mod terminal;
pub(crate) use lock_screen::{lock_handoff, lock_screen};
pub(crate) use tasks::{background as window_background, icon_transition, window, window_shadow};

#[cfg(test)]
mod surface_tests;

mod key_portfolio;
mod notifications;
pub(crate) use notifications::banner as notification_banner;

mod calls;
