//! Circular folder previews and a compact editor above the shared keyboard.
use super::*;
use crate::state::orbit::{EditorMode, NameTarget, OrbitAction};
use gen_desktop::orbit::{FolderId, Item, Level};

pub(super) fn folder(
    c: &mut Canvas<'_>,
    ui: &UiState,
    r: Rect,
    id: FolderId,
    pressed: bool,
    b: crate::Backdrop<'_>,
) {
    let r = if pressed { r.inset(2) } else { r };
    crate::app_icons::draw_container(
        c,
        r,
        crate::app_icons::Appearance {
            pressed,
            high_contrast: ui.high_contrast,
            refraction: c.material_refraction(),
        },
        Some(b),
    );
    let items = ui.desktop.orbit().children(Some(id));
    let count = items.map_or(0, |i| {
        i.iter()
            .flatten()
            .filter(|v| !matches!(v, Item::Category(_)))
            .count()
    });
    if count == 0 {
        icons::draw(c, Icon::Folder, r.x + r.w / 4, r.y + r.h / 4, r.w / 2, MINT);
        return;
    }
    // A fixed 2x2 preview, never recursively painted: deep folders cost the same.
    let size = r.w * 18 / 64;
    let gap = r.w * 4 / 64;
    for (i, item) in items
        .into_iter()
        .flatten()
        .flatten()
        .filter(|v| !matches!(v, Item::Category(_)))
        .take(4)
        .enumerate()
    {
        let column = if ui.handedness().mirrored() {
            1 - i % 2
        } else {
            i % 2
        };
        let x = r.x + (r.w - size * 2 - gap) / 2 + column as i32 * (size + gap);
        let y = r.y + (r.h - size * 2 - gap) / 2 + (i / 2) as i32 * (size + gap);
        match item {
            Item::App(id) => application_icon(c, ui, Rect::new(x, y, size, size), *id, false, None),
            Item::Folder(_) => {
                c.circle(x + size / 2, y + size / 2, size / 2, LAVENDER, 42);
                icons::draw(c, Icon::Folder, x + 2, y + 2, size - 4, LAVENDER);
            }
            Item::Category(_) => {}
        }
    }
}
fn level_name(ui: &UiState, level: Level) -> &str {
    level
        .and_then(|id| ui.desktop.orbit().folder(id))
        .map_or(ui.tr("Applications"), |f| f.name.as_str())
}
pub(super) fn editor(c: &mut Canvas<'_>, ui: &UiState, now: u64, b: crate::Backdrop<'_>) {
    let Some(mode) = ui.orbit_editor_mode() else {
        return;
    };
    let saved = (c.offset_y, c.opacity, c.clip());
    let p = ui.progress(now) as i32;
    c.offset_y += (1024 - p) * 8 / 1024;
    c.opacity = (i32::from(saved.1) * p / 1024) as u8;
    let panel = layout::orbit::panel(ui);
    Material::Overlay.paint(c, panel, 24, Some(b), ui.high_contrast);
    let title = match mode {
        EditorMode::CategoryApps(id) => ui
            .desktop
            .orbit()
            .category(id)
            .map_or("", |c| c.name.as_str()),
        EditorMode::Folder(id) => level_name(ui, Some(id)),
        EditorMode::Category(id) => ui
            .desktop
            .orbit()
            .category(id)
            .map_or("", |c| c.name.as_str()),
        EditorMode::Move { target, .. } => level_name(ui, target),
        EditorMode::Name(NameTarget::Rename(_) | NameTarget::RenameCategory(_)) => {
            ui.tr("Renommer")
        }
        EditorMode::Name(NameTarget::CreateCategory(_)) => ui.tr("Nouvelle catégorie"),
    };
    let back = matches!(
        mode,
        EditorMode::Move {
            target: Some(_),
            ..
        }
    );
    let heading = Rect::new(56, 158, if back { 264 } else { 316 }, 24);
    let heading_x = ui.handedness().x(heading.x, heading.w, crate::WIDTH as i32);
    fitted(c, heading_x, 158, heading.w, title, Font::Label, INK);
    fitted(
        c,
        heading_x,
        186,
        heading.w,
        match mode {
            EditorMode::CategoryApps(_) => ui.tr("CLASSER LES APPS"),
            EditorMode::Move { .. } => ui.tr("DÉPLACER"),
            EditorMode::Folder(_) => ui.tr("DOSSIER"),
            EditorMode::Category(_) => ui.tr("CATÉGORIE"),
            EditorMode::Name(_) => ui.tr("FAVORIS"),
        },
        Font::Small,
        MINT,
    );
    round_button(c, layout::orbit::close(ui), Icon::Close, SECONDARY, false);
    if back {
        back_button(c, layout::orbit::back(ui), false);
    }
    if ui.orbit_naming() {
        let field = layout::orbit::name(ui);
        Material::Inset.paint(c, field, field.h / 2, Some(b), ui.high_contrast);
        let text = &ui.orbit_editor.as_ref().expect("editor").name;
        let (start, end) = layout::text_window(text, field.w - 36);
        c.clip_content(field.inset(12));
        if text.as_str().is_empty() {
            c.text(field.x + 18, field.y + 20, ui.tr("Nom"), Font::Body, MUTED);
        } else {
            c.text(
                field.x + 18,
                field.y + 20,
                &text.as_str()[start..end],
                Font::Body,
                INK,
            );
        }
        if ui.keyboard.caret_visible(now) {
            let x = field.x
                + 18
                + crate::typography::width(&text.as_str()[start..text.cursor()], Font::Body);
            c.round_rect(Rect::new(x, field.y + 19, 2, 24), 1, MINT, 255);
        }
        c.set_clip(saved.2);
        round_button(
            c,
            layout::orbit::save(ui),
            Icon::Arrow,
            if text.as_str().trim().is_empty() {
                MUTED
            } else {
                MINT
            },
            true,
        );
    } else {
        let list = layout::orbit::LIST;
        c.clip_content(list.viewport);
        for index in list.visible(ui.list_count(), ui.list_scroll_offset()) {
            let Some(action) = ui.orbit_row_action(index) else {
                continue;
            };
            let r = list.row(index, ui.list_scroll_offset());
            let enabled = ui.orbit_row_enabled(action);
            let (icon, label) = match action {
                OrbitAction::CategoryApps(_) => (Icon::Plus, ui.tr("Ajouter des applications")),
                OrbitAction::NewFolder => (Icon::Folder, ui.tr("Nouveau dossier")),
                OrbitAction::NewCategory => (Icon::Grid, ui.tr("Nouvelle catégorie")),
                OrbitAction::Rename => (Icon::Note, ui.tr("Renommer")),
                OrbitAction::Move => (Icon::Arrow, ui.tr("Déplacer")),
                OrbitAction::Delete => (Icon::Trash, ui.tr("Supprimer")),
                OrbitAction::Place => (Icon::Arrow, ui.tr("Placer ici")),
                OrbitAction::Destination(id) => (Icon::Folder, level_name(ui, Some(id))),
                OrbitAction::ToggleApp(id) => (Icon::Grid, ui.app_label(id)),
                OrbitAction::ToggleFavorite(item) => (
                    Icon::Star,
                    if ui.desktop.orbit().favorites().contains(&Some(item)) {
                        ui.tr("Retirer des favoris")
                    } else {
                        ui.tr("Ajouter aux favoris")
                    },
                ),
                _ => continue,
            };
            let color = if !enabled {
                MUTED
            } else if action == OrbitAction::Delete {
                RED
            } else {
                MINT
            };
            let ir = Rect::new(
                ui.handedness().x(r.x + 8, 44, crate::WIDTH as i32),
                r.y + 10,
                44,
                44,
            );
            if let OrbitAction::ToggleApp(id) = action {
                application_icon(c, ui, ir, id, ui.pressed(Action::Orbit(action)), None);
            } else {
                round_button(c, ir, icon, color, ui.pressed(Action::Orbit(action)));
            }
            let source = if let (EditorMode::CategoryApps(category), OrbitAction::ToggleApp(id)) =
                (mode, action)
            {
                let parent = ui.desktop.orbit().section(Item::App(id));
                icons::draw(
                    c,
                    if parent == Some(category) {
                        Icon::Close
                    } else {
                        Icon::Plus
                    },
                    ui.handedness().x(r.x + r.w - 30, 18, crate::WIDTH as i32),
                    r.y + 23,
                    18,
                    if parent == Some(category) {
                        MINT
                    } else {
                        SECONDARY
                    },
                );
                parent
                    .filter(|p| *p != category)
                    .and_then(|id| ui.desktop.orbit().category(id))
                    .map(|c| c.name.as_str())
            } else {
                None
            };
            fitted(
                c,
                ui.handedness().x(r.x + 68, r.w - 110, crate::WIDTH as i32),
                r.y + if source.is_some() { 13 } else { 23 },
                r.w - 110,
                label,
                Font::Body,
                if enabled { INK } else { MUTED },
            );
            if let Some(source) = source {
                fitted(
                    c,
                    ui.handedness().x(r.x + 68, r.w - 110, crate::WIDTH as i32),
                    r.y + 37,
                    r.w - 110,
                    source,
                    Font::Small,
                    SECONDARY,
                );
            }
        }
        c.set_clip(saved.2);
        list_scrollbar(c, list, ui.list_count(), ui.list_scroll_offset());
    }
    c.offset_y = saved.0;
    c.opacity = saved.1;
    if ui.orbit_naming() {
        super::keyboard::keyboard(c, ui, now, b);
    }
    c.offset_y = saved.0;
    c.opacity = saved.1;
    c.set_clip(saved.2);
}
