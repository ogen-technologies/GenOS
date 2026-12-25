//! Trusted native-window surfaces and transitions.
use super::*;

pub(crate) fn window_shadow(
    c: &mut Canvas<'_>,
    _ui: &UiState,
    _now: u64,
    bounds: Rect,
    radius: i32,
) {
    c.shadow(
        bounds,
        radius,
        8,
        crate::composition::window_shadow_alpha(bounds),
    );
}

pub(crate) fn window(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    if ui.modal.is_some() {
        panels::modal_content(c, ui, shell, ui.modal, now, b);
    } else {
        page(c, ui.screen, ui, shell, now, b);
    }
}
pub(crate) fn background(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    let screen = ui.window_background();
    if screen.index().is_some() {
        let destination = ui.launcher_return().destination;
        if destination.modal == Some(Modal::Communication) {
            super::launcher_composition::draw_communication(
                c,
                ui,
                shell,
                now,
                b,
                screen.index().unwrap_or(1) * 1024,
            );
        } else {
            super::launcher_composition::draw_position(
                c,
                ui,
                shell,
                now,
                b,
                screen.index().unwrap_or(1) * 1024,
            );
        }
        if destination.search {
            super::search::inline(c, ui, shell, now, b);
        }
    } else {
        page(c, screen, ui, shell, now, b);
    }
}
pub(crate) fn icon_transition(
    c: &mut Canvas<'_>,
    ui: &UiState,
    presentation: crate::composition::WindowPresentation,
) {
    let Some(id) = ui.foreground_window() else {
        return;
    };
    if presentation.icon_alpha > 0 {
        let previous = c.opacity;
        c.opacity = (u16::from(previous) * u16::from(presentation.icon_alpha) / 255) as u8;
        application_icon(
            c,
            ui,
            crate::app_icons::transition_bounds(presentation.bounds),
            id,
            false,
            None,
        );
        c.opacity = previous;
    }
}
pub(crate) fn indicator(c: &mut Canvas<'_>, ui: &UiState, now: u64) {
    let opacity = ui.navigation_indicator_opacity(now);
    if opacity == 0 {
        return;
    }
    c.round_rect(layout::tasks::INDICATOR, 3, INK, opacity);
}
