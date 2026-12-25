use super::*;
use crate::controls_layout::ControlsLayout;
use core::fmt::Write;
use gen_desktop::controls::Destination;

pub(super) fn controls(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    let l = ui.controls_layout(now);
    let opacity = c.opacity;
    c.opacity = (i32::from(opacity) * l.progress / 1024) as u8;
    if !layout::desktop::ENABLED {
        Material::Card.paint(c, l.favorites, 28, Some(b), ui.high_contrast);
        for control in ui
            .controls_arrangement()
            .favorites()
            .iter()
            .flatten()
            .copied()
        {
            c.opacity = opacity;
            control_tile(c, ui, shell, b, l, control, now);
        }
    } else {
        c.line(
            l.favorites.x + 8,
            l.favorites.y + l.favorites.h + 4,
            l.favorites.x + l.favorites.w - 8,
            l.favorites.y + l.favorites.h + 4,
            INK,
            18,
        );
    }
    let clip = c.clip();
    c.clip_content(l.grid_viewport);
    for control in ui.controls_arrangement().pool() {
        c.opacity = opacity;
        control_tile(c, ui, shell, b, l, control, now);
    }
    c.opacity = (i32::from(opacity) * l.progress / 1024) as u8;
    if let Some(drag) = ui.drag.filter(|d| matches!(d.item, DragItem::Control(_))) {
        let target = ui.controls_drop_target(drag.x, drag.y, now);
        for index in l.visible_slots() {
            let r = l.pool(index);
            let visible = r.intersection(l.grid_viewport);
            if visible.w >= 44 && visible.h >= 44 {
                drop_marker(
                    c,
                    r,
                    target == Some(Destination::Grid(index)),
                    ui.high_contrast,
                );
            }
        }
        c.set_clip(clip);
        for index in 0..5 {
            let r = l.favorite_slot(index);
            drop_marker(
                c,
                r,
                target == Some(Destination::Favorite(index)),
                ui.high_contrast,
            );
            if ui.controls_arrangement().favorites()[index].is_none() {
                icons::draw(
                    c,
                    Icon::Plus,
                    r.x + (r.w - 20) / 2,
                    r.y + (r.h - 20) / 2,
                    20,
                    SECONDARY,
                );
            }
        }
    }
    c.set_clip(clip);
    // New panel-only surfaces share the morph phase; the migrating favorites
    // above retain their full opacity all the way from the closed header.
    c.opacity = (u16::from(opacity) * u16::from(l.header_actions_alpha()) / 255) as u8;
    button(c, ui, l.lock, Icon::Lock, b);
    button(c, ui, l.power, Icon::Power, b);
    let notifications = l.notifications();
    button(c, ui, notifications, Icon::Message, b);
    if ui.notification_count() > 0 {
        c.circle(
            notifications.x + notifications.w - 4,
            notifications.y + 5,
            6,
            MINT,
            240,
        );
    }
    c.opacity = (u16::from(opacity) * u16::from(l.tools_alpha()) / 255) as u8;
    let r = l.brightness;
    if !layout::desktop::ENABLED || ui.high_contrast {
        Material::Inset.paint(c, r, 24, Some(b), ui.high_contrast);
    }
    let thumb_x = l.brightness_x(ui.desktop.brightness());
    let start_x = l.brightness_x(35);
    c.round_rect(
        Rect::new(r.x + 24, r.y + 22, r.w - 48, 4),
        2,
        SECONDARY,
        100,
    );
    c.round_rect(
        Rect::new(start_x.min(thumb_x), r.y + 22, (thumb_x - start_x).abs(), 4),
        2,
        MINT,
        210,
    );
    let thumb = if layout::desktop::ENABLED { 14 } else { 20 };
    let glyph = if layout::desktop::ENABLED { 16 } else { 20 };
    c.circle(thumb_x, r.y + r.h / 2, thumb, MINT, 220);
    icons::draw(
        c,
        Icon::Sun,
        thumb_x - glyph / 2,
        r.y + (r.h - glyph) / 2,
        glyph,
        DEEP,
    );

    let privacy = l.privacy;
    if layout::desktop::ENABLED && !ui.high_contrast {
        c.round_rect(privacy, 12, INK, 6);
    } else {
        Material::Card.paint(c, privacy, 24, Some(b), ui.high_contrast);
    }
    let shield = l.header.project(Rect::new(
        privacy.x + 16,
        privacy.y + (privacy.h - 24) / 2,
        24,
        24,
    ));
    icons::draw(c, Icon::Shield, shield.x, shield.y, 24, MINT);
    let title = l.header.project(Rect::new(
        privacy.x + 54,
        privacy.y + 15,
        privacy.w - 104,
        20,
    ));
    c.text(title.x, title.y, ui.tr("Confidentialité"), Font::Label, INK);
    let blocked = gen_policy::Resource::ALL
        .iter()
        .filter(|r| shell.policy().killed(**r))
        .count();
    let mut detail = Text::default();
    let _ = write!(
        detail,
        "{} · {} {}",
        if shell.policy().locked() {
            ui.tr("Session fermée")
        } else {
            ui.tr("Session ouverte")
        },
        blocked,
        ui.tr("accès système coupés")
    );
    fitted(
        c,
        title.x,
        privacy.y + 37,
        privacy.w - 104,
        detail.as_str(),
        Font::Small,
        SECONDARY,
    );
    let arrow = l.header.project(Rect::new(
        privacy.x + privacy.w - 36,
        privacy.y + (privacy.h - 20) / 2,
        20,
        20,
    ));
    icons::draw(c, Icon::Arrow, arrow.x, arrow.y, 20, SECONDARY);
    c.opacity = opacity;
}

/// PC favorites are the header's own icons, painted once above its fixed
/// background. Their layout also owns hit testing and drag destinations.
pub(super) fn header_favorites(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    let opacity = c.opacity;
    let backdrop = c.public_backdrop();
    if let Some(pair) = backdrop {
        c.set_material_backdrop(Some(crate::MaterialBackdrop::single(pair.filtered)));
    }
    let l = ui.controls_layout(now);
    for control in ui
        .controls_arrangement()
        .favorites()
        .iter()
        .flatten()
        .copied()
    {
        c.opacity = opacity;
        control_tile(c, ui, shell, b, l, control, now);
    }
    if let Some(pair) = backdrop {
        c.set_material_backdrop(Some(pair));
    }
    c.opacity = opacity;
}

/// Public geometry only: one faint circular guide per admitted destination,
/// with a clearer contour and soft fill for the cell currently under the finger.
fn drop_marker(c: &mut Canvas<'_>, r: Rect, selected: bool, contrast: bool) {
    // Keep the selected contour outside the floating 64-unit control so the
    // destination remains visible even when the pointer is exactly centred.
    let r = r.inset(if selected { -5 } else { -2 });
    if selected {
        c.round_rect(
            r.inset(2),
            r.w / 2 - 2,
            if contrast { INK } else { MINT },
            20,
        );
    }
    c.stroke_circle(
        (r.x * 2 + r.w) * 128,
        (r.y * 2 + r.h) * 128,
        (r.w - 2) * 128,
        if selected { 320 } else { 192 },
        if selected && !contrast { MINT } else { INK },
        if selected {
            180
        } else if contrast {
            90
        } else {
            45
        },
    );
}

fn button(c: &mut Canvas<'_>, ui: &UiState, r: Rect, icon: Icon, b: crate::Backdrop<'_>) {
    Material::Control.paint(c, r, r.w / 2, Some(b), ui.high_contrast);
    icons::draw(
        c,
        icon,
        r.x + (r.w - 24) / 2,
        r.y + (r.h - 24) / 2,
        24,
        SECONDARY,
    );
}

fn control_tile(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    b: crate::Backdrop<'_>,
    l: ControlsLayout,
    control: Control,
    now: u64,
) {
    let opacity = c.opacity;
    let pinned = ui.controls_arrangement().is_pinned(control);
    let r = ui.control_rect_in(l, control, now);
    let (color, on, status) = control_state(ui, shell, control);
    let phase = if pinned {
        1024
    } else {
        ui.controls_arrangement()
            .pool_index(control)
            .map_or(0, |i| l.pool_phase(i))
    };
    c.opacity = (i32::from(opacity) * phase / 1024) as u8;
    if ui
        .drag
        .is_some_and(|drag| drag.item == DragItem::Control(control))
    {
        return;
    }
    if !pinned && !layout::desktop::ENABLED {
        Material::Control.paint(c, r, r.w / 2, Some(b), ui.high_contrast);
    }
    c.opacity = if pinned { opacity } else { c.opacity };
    if on || ui.pressed(Action::Control(control)) || ui.desktop_hovered(Action::Control(control), r)
    {
        if layout::desktop::ENABLED {
            let padding = if pinned {
                crate::launcher_space::mix(2, 4, l.progress)
            } else {
                4
            };
            let radius = if pinned {
                crate::launcher_space::mix(16, 12, l.progress)
            } else {
                12
            };
            c.round_rect(r.inset(padding), radius, color, 18);
        } else {
            c.circle(r.x + r.w / 2, r.y + r.h / 2, 20, color, 18);
        }
    }
    let size = if pinned {
        crate::launcher_space::mix(20, 28, l.progress)
    } else {
        28
    };
    icons::draw(
        c,
        control_icon(control),
        r.x + (r.w - size) / 2,
        r.y + (r.h - size) / 2,
        size,
        color,
    );
    if on {
        c.circle(r.x + r.w / 2, r.y + r.h - 5, 2, color, 255);
    }
    c.opacity = (i32::from(opacity) * phase / 1024 * i32::from(l.label_alpha()) / 255) as u8;
    // Labels appear once favorites and the pool occupy their separate rows.
    centered_fitted(
        c,
        l.label(r, pinned, false),
        ui.tr(control.name()),
        l.label_font,
        INK,
    );
    centered_fitted(c, l.label(r, pinned, true), status, l.label_font, MUTED);
}
