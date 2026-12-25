//! One desktop, one dock. Child catalogue and widget projections retain their
//! normal owners; PC composition changes geometry rather than duplicating data.
use super::*;
use crate::state::desktop_shell::DesktopAction;

pub(super) fn overlay(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    if ui.modal == Some(Modal::Controls) {
        let alpha = c.opacity;
        let p = ui.progress(now) as i32;
        // Glass must transmit the same filtered field as the global backdrop,
        // rather than restoring sharp wallpaper inside each card. Scope the
        // source to this overlay and its header extension; the rest of the
        // header and the dock keep their ordinary material.
        let backdrop = c.public_backdrop();
        if let Some(pair) = backdrop {
            c.set_material_backdrop(Some(crate::MaterialBackdrop::single(pair.filtered)));
        }
        let surface = layout::desktop::overview_surface(p);
        let radius = 16 * p / 1024;
        // The top corners are above the canvas: the header and its extension
        // have one material, one edge and no seam across the favorite row.
        Material::Shell.paint(
            c,
            Rect::new(surface.x, -radius, surface.w, surface.h + radius),
            radius,
            Some(b),
            ui.high_contrast,
        );
        c.opacity = (i32::from(alpha) * p / 1024) as u8;
        let l = ui.launcher_layout(now);
        widgets::widgets(c, ui, shell, now, b, l);
        c.opacity = alpha;
        let clip = c.clip();
        c.clip_content(surface);
        control_center::controls(c, ui, shell, now, b);
        c.set_clip(clip);
        c.set_material_backdrop(backdrop);
        c.opacity = alpha;
    } else if ui.desktop_apps_extent(now) > 0 {
        let alpha = c.opacity;
        let p = ui.desktop_apps_extent(now);
        if ui.navigation_spec().animation != crate::navigation::Animation::Slide {
            c.opacity = (i32::from(alpha) * p / 1024) as u8;
        }
        let content = ui.launcher_layout(now).content;
        Material::Shell.paint(c, content.inset(-16), 20, Some(b), ui.high_contrast);
        library::draw(c, ui, ui.launcher_layout(now), b, now);
        c.opacity = alpha;
    }
}

pub(super) fn header_background(
    c: &mut Canvas<'_>,
    ui: &UiState,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    let original = c.clip();
    let width = if ui.modal == Some(Modal::Controls) && ui.desktop_composition() {
        layout::desktop::overview_surface(ui.progress(now) as i32).x
    } else {
        crate::WIDTH as i32
    };
    // The right segment was painted once by the continuous Controls surface.
    // Clip the remaining header so its glass/shadow cannot overpaint that edge
    // or the icons travelling below it.
    if width < crate::WIDTH as i32 {
        c.clip_content(Rect::new(0, 0, width, layout::HEADER_HEIGHT));
    }
    Material::Shell.paint(
        c,
        Rect::new(0, 0, crate::WIDTH as i32, layout::HEADER_HEIGHT),
        0,
        Some(b),
        ui.high_contrast,
    );
    c.set_clip(original);
}
pub(super) fn dock(c: &mut Canvas<'_>, ui: &UiState, now: u64, b: crate::Backdrop<'_>) {
    if !ui.desktop_root()
        || !matches!(
            ui.modal,
            None | Some(Modal::Controls | Modal::Application(_))
        )
    {
        return;
    }
    let mut slots = ui.desktop_dock_at(now);
    let Some((_, first)) = slots.next() else {
        return;
    };
    let last = slots.last().map_or(first, |(_, r)| r);
    let r = Rect::new(
        first.x - 6,
        first.y - 4,
        last.x + last.w - first.x + 12,
        gen_desktop::windows::DESKTOP_DOCK_HEIGHT,
    );
    Material::Shell.paint(c, r, 18, Some(b), ui.high_contrast);
    for (action, r) in ui.desktop_dock_at(now) {
        let alpha = c.opacity;
        c.opacity = (u16::from(alpha) * u16::from(ui.desktop_dock_alpha(action, now)) / 255) as u8;
        let active = match action {
            Action::Desktop(DesktopAction::Overview) => ui.modal == Some(Modal::Controls),
            Action::Desktop(DesktopAction::Applications) => ui.screen == Screen::Applications,
            Action::Launch(id) | Action::ResumeTask(id) => ui.modal == Some(Modal::Application(id)),
            _ => false,
        };
        if active || ui.desktop_hovered(action, r) {
            c.round_rect(
                r.inset(3),
                12,
                if active { MINT } else { INK },
                if active { 24 } else { 16 },
            );
        }
        match action {
            Action::Launch(id) | Action::ResumeTask(id) => {
                let icon = Rect::new(r.x + 8, r.y + 6, 28, 28);
                application_icon(c, ui, icon, id, ui.pressed(action), Some(b));
                if let Some(w) = ui.desktop_window(id) {
                    c.round_rect(
                        Rect::new(r.x + (r.w - 10) / 2, r.y + r.h - 5, 10, 2),
                        1,
                        if w.minimized { SECONDARY } else { MINT },
                        220,
                    );
                }
            }
            Action::Desktop(which) => icons::draw(
                c,
                match which {
                    DesktopAction::Overview => Icon::Activity,
                    DesktopAction::Applications => Icon::Grid,
                },
                r.x + (r.w - 22) / 2,
                r.y + (r.h - 22) / 2,
                22,
                if active { MINT } else { INK },
            ),
            _ => {}
        }
        c.opacity = alpha;
    }
}

pub(super) fn settings(c: &mut Canvas<'_>, ui: &UiState, shell: &Shell, now: u64) {
    let l = layout::settings::desktop(ui);
    Material::Inset.paint(c, l.sidebar, 12, None, ui.high_contrast);
    for (i, (screen, label, icon)) in layout::settings::SECTIONS.iter().enumerate() {
        let r = l.section(i);
        let selected = layout::settings::section_for(ui.settings_screen()) == *screen;
        if selected {
            c.round_rect(r, 12, MINT, 24);
            c.round_rect(Rect::new(r.x + 2, r.y + 10, 3, 20), 1, MINT, 230);
        }
        icons::draw(
            c,
            *icon,
            r.x + 10,
            r.y + 10,
            20,
            if selected { MINT } else { SECONDARY },
        );
        if l.sidebar.w > 100 {
            fitted(
                c,
                r.x + 40,
                r.y + 12,
                r.w - 48,
                ui.tr(label),
                Font::Label,
                INK,
            );
        }
    }
    if ui.settings_screen() != Screen::Settings {
        back_button(c, l.back, false);
    }
    let alpha = c.opacity;
    if let Some(m) = ui.desktop_shell.settings_motion.filter(|m| m.active(now)) {
        let p = m.progress(now);
        c.opacity = (i32::from(alpha) * (512 + p / 2) / 1024) as u8;
    }
    super::settings::settings(
        c,
        ui,
        shell,
        now,
        ui.settings_screen(),
        ui.list_scroll_offset(),
    );
    c.opacity = alpha;
}

pub(super) fn hint(c: &mut Canvas<'_>, ui: &UiState, now: u64) {
    if let Some((r, label)) = ui.desktop_tooltip(now) {
        Material::Window.paint(c, r, 8, None, ui.high_contrast);
        centered_fitted(c, r, label, Font::Small, INK);
    }
}
pub(super) fn keyboard_button(c: &mut Canvas<'_>, ui: &UiState, now: u64) {
    if !ui.keyboard.focused() || (!ui.query_active() && !ui.home_search_visible()) {
        return;
    }
    let r = ui.desktop_keyboard_button(now);
    if ui.desktop_hovered(Action::ToggleKeyboard, r) || ui.keyboard.visible() {
        c.round_rect(r.inset(2), 8, MINT, 24);
    }
    crate::components::keyboard_icon(c, Rect::new(r.x + 8, r.y + 10, 20, 16), SECONDARY);
}
pub(super) fn window_button(
    c: &mut Canvas<'_>,
    ui: &UiState,
    window: gen_desktop::windows::Window,
    index: usize,
    r: Rect,
) {
    let hover = ui.desktop_chrome_hovered(window.id(), index as u8);
    if hover {
        c.round_rect(
            r.inset(1),
            7,
            if index == 2 { RED } else { INK },
            if index == 2 { 64 } else { 18 },
        );
    }
    let ink = if index == 2 && hover { INK } else { SECONDARY };
    let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
    match index {
        0 => c.round_rect(Rect::new(x - 6, y + 3, 12, 2), 1, ink, 255),
        1 => {
            let b = Rect::new(x - 6, y - 6, 12, 12);
            if window.maximized() {
                c.line(b.x + 3, b.y - 2, b.x + 13, b.y - 2, ink, 230);
                c.line(b.x + 13, b.y - 2, b.x + 13, b.y + 8, ink, 230);
            }
            c.line(b.x, b.y, b.x + b.w, b.y, ink, 230);
            c.line(b.x, b.y, b.x, b.y + b.h, ink, 230);
            c.line(b.x, b.y + b.h, b.x + b.w, b.y + b.h, ink, 230);
            c.line(b.x + b.w, b.y, b.x + b.w, b.y + b.h, ink, 230);
        }
        _ => icons::draw(c, Icon::Close, x - 8, y - 8, 16, ink),
    }
}
