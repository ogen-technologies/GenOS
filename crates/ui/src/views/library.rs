//! Applications: independent catalogue, category shelves and centered groups.
use super::*;
use crate::{launcher_space::LauncherLayout, library_layout as ll};
use gen_desktop::orbit::Item;
fn item(c: &mut Canvas<'_>, ui: &UiState, r: Rect, value: Item, b: crate::Backdrop<'_>, now: u64) {
    crate::materials::edit_lift(
        c,
        r,
        r.w / 2,
        ui.edit_elevation(ll::edit_identity(value), now),
    );
    let text = match value {
        Item::App(id) => {
            application_icon(c, ui, r, id, ui.pressed(Action::Launch(id)), Some(b));
            ui.app_label(id)
        }
        Item::Folder(id) => {
            super::orbit::folder(c, ui, r, id, false, b);
            ui.desktop
                .orbit()
                .folder(id)
                .map_or("", |f| f.name.as_str())
        }
        Item::Category(_) => return,
    };
    let label = Rect::new(r.x - 8, r.y + r.h + 6, r.w + 16, 30);
    if r.w < 60 {
        centered_fitted(c, label, text, Font::Small, INK);
    } else {
        launcher::app_label(c, label, text);
    }
}
pub(crate) fn draw(
    c: &mut Canvas<'_>,
    ui: &UiState,
    l: LauncherLayout,
    b: crate::Backdrop<'_>,
    now: u64,
) {
    let expandable = ui.library_expandable();
    let heading = ll::heading(l, ui.editing(), expandable);
    fitted(
        c,
        heading.x,
        heading.y + 10,
        heading.w,
        ui.tr("Applications"),
        Font::Heading,
        INK,
    );
    if ui.editing() {
        round_button(c, l.library_back(), Icon::Check, MINT, false);
    }
    let title = ll::section_title(l, ui.editing(), expandable);
    fitted(
        c,
        title.x,
        title.y + 9,
        title.w,
        "Toutes les apps",
        Font::Label,
        SECONDARY,
    );
    if expandable {
        round_button(
            c,
            ll::expand(l, ui.editing()),
            if ui.library_expanded() {
                Icon::Shift
            } else {
                Icon::Down
            },
            SECONDARY,
            ui.pressed(Action::ToggleLibraryExpanded),
        );
    }
    if ui.editing() {
        round_button(
            c,
            ll::add(l),
            Icon::Plus,
            MINT,
            ui.pressed(Action::Orbit(crate::OrbitAction::Add)),
        );
    }
    let old = c.clip();
    let opacity = c.opacity;
    if ui.search_replaces_content() {
        c.opacity = (i32::from(opacity) * (1024 - ui.search_layout(now).progress) / 1024) as u8;
    }
    c.clip_content(l.apps_viewport());
    let content_opacity = c.opacity;
    for p in ui.library_placements_for(None, l, now) {
        if p.target.intersection(l.apps_viewport()).w <= 0
            || p.target.intersection(l.apps_viewport()).h <= 0
        {
            continue;
        }
        c.opacity =
            (u16::from(content_opacity) * u16::from(ui.library_cell_alpha(&p, now)) / 255) as u8;
        if p.icon.h == 36 {
            let name = p
                .category
                .and_then(|id| ui.desktop.orbit().category(id))
                .map_or("Groupes", |c| c.name.as_str());
            fitted(
                c,
                p.icon.x + 4,
                p.icon.y + 7,
                p.icon.w - 8,
                name,
                Font::Label,
                INK,
            );
            if p.category.is_some() && p.target.h > p.icon.h {
                fitted(
                    c,
                    p.icon.x + 4,
                    p.icon.y + 54,
                    p.icon.w - 8,
                    ui.tr("Catégorie vide"),
                    Font::Label,
                    SECONDARY,
                );
                paragraph(
                    c,
                    Rect::new(p.icon.x + 4, p.icon.y + 80, p.icon.w - 8, 44),
                    ui.tr("Glissez des applications ici"),
                    Font::Small,
                    MUTED,
                );
            }
        } else if !ui.library_placement_dragged(&p) {
            if !p.catalogue && ui.library_group_target() == Some(p.item) {
                c.round_rect(p.icon.inset(-6), 22, MINT, 65);
            }
            item(c, ui, p.icon, p.item, b, now);
        }
    }
    c.opacity = content_opacity;
    c.set_clip(old);
    for p in ui.library_placements_for(None, l, now) {
        if !ui.editing()
            && p.icon.h == 36
            && p.category.is_some()
            && ll::section_items(ui.desktop.orbit(), p.category).count() > 5
        {
            c.clip_content(ll::shelf_gesture_viewport(l));
            for (i, hint) in ll::shelf_hints(l, p.icon).into_iter().enumerate() {
                if hint.intersection(ll::shelf_gesture_viewport(l)).h > 0 {
                    scroll_chevron(c, hint, i == 1, ui.high_contrast);
                }
            }
            c.set_clip(old);
        }
        if ui.library_placement_dragged(&p) {
            item(c, ui, p.icon, p.item, b, now);
            break;
        }
    }
    c.opacity = opacity;
}

/// The group is a launcher overlay, outside the shelf's content clip.
pub(crate) fn group(c: &mut Canvas<'_>, ui: &UiState, b: crate::Backdrop<'_>, now: u64) {
    let opacity = c.opacity;
    if let Some((id, panel, alpha)) = ui.group_presentation(now) {
        c.opacity = (u16::from(opacity) * u16::from(alpha) / 255) as u8;
        c.round_rect(
            Rect::new(0, 0, crate::WIDTH as i32, crate::HEIGHT as i32),
            0,
            crate::theme::DEEP,
            115,
        );
        Material::Overlay.paint(c, panel, 32, Some(b), ui.high_contrast);
        let name = ui
            .desktop
            .orbit()
            .folder(id)
            .map_or("Groupe", |f| f.name.as_str());
        fitted(
            c,
            panel.x + 24,
            panel.y + 20,
            panel.w - 136,
            name,
            Font::Title,
            INK,
        );
        round_button(
            c,
            ll::group_search(panel),
            Icon::Search,
            MINT,
            ui.pressed(Action::Search),
        );
        round_button(
            c,
            Rect::new(panel.x + panel.w - 52, panel.y + 8, 44, 44),
            Icon::Close,
            SECONDARY,
            false,
        );
        let clip = c.clip();
        c.clip_content(Rect::new(
            panel.x + 8,
            panel.y + 56,
            panel.w - 16,
            panel.h - 80,
        ));
        let offset = ui.group_offset(now);
        if let Some(children) = ui.desktop.orbit().children(Some(id)) {
            for (index, app) in children.iter().flatten().enumerate() {
                let page = index / ll::GROUP_PAGE;
                let mut r = ll::group_item(panel, index % ll::GROUP_PAGE);
                r.x += (page as i32 - ui.group_page() as i32) * panel.w + offset;
                if r.x + r.w >= panel.x && r.x < panel.x + panel.w {
                    item(c, ui, r, *app, b, now);
                }
            }
        }
        c.set_clip(clip);
        let pages = ui.desktop.orbit().count(Some(id)).div_ceil(ll::GROUP_PAGE);
        for page in 0..pages {
            c.round_rect(
                Rect::new(
                    panel.x + panel.w / 2 - (pages as i32 * 12) / 2 + page as i32 * 12,
                    panel.y + panel.h - 18,
                    6,
                    6,
                ),
                3,
                if page == ui.group_page() { MINT } else { MUTED },
                220,
            );
        }
        c.opacity = opacity;
    }
}
pub(crate) fn hit(ui: &UiState, l: LauncherLayout, x: i32, y: i32, now: u64) -> Option<Action> {
    if let Some(id) = ui.library_level() {
        let (_, panel, _) = ui.group_presentation(now)?;
        if ll::group_search(panel).contains(x, y) {
            return Some(Action::Search);
        }
        if !panel.contains(x, y)
            || Rect::new(panel.x + panel.w - 52, panel.y + 8, 44, 44).contains(x, y)
        {
            return Some(Action::Close);
        }
        return ui
            .desktop
            .orbit()
            .children(Some(id))?
            .iter()
            .flatten()
            .find_map(|item| {
                ui.group_item_bounds(*item, now)
                    .filter(|r| r.inset(-10).contains(x, y))
                    .map(|_| UiState::radial_action(*item))
            });
    }
    if ui.editing() && l.library_back().contains(x, y) {
        return Some(Action::Orbit(crate::OrbitAction::Done));
    }
    if ui.library_expandable() && ll::expand(l, ui.editing()).contains(x, y) {
        return Some(Action::ToggleLibraryExpanded);
    }
    if ui.library_add(now).is_some_and(|r| r.contains(x, y)) {
        return Some(Action::Orbit(crate::OrbitAction::Add));
    }
    if !ui.search_replaces_content()
        && l.apps_viewport().contains(x, y)
        && let Some(p) = ui.library_item_at(x, y, now)
    {
        if p.icon.h == 36 && !ui.editing() {
            return None;
        }
        return Some(UiState::radial_action(p.item));
    }
    None
}
