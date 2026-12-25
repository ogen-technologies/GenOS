//! Anchored, compact actions. The icon and menu animate locally; the page stays put.
use super::*;
use crate::AppMenuAction;
pub(super) fn draw(c: &mut Canvas<'_>, ui: &UiState, app: AppId, now: u64, b: crate::Backdrop<'_>) {
    let Some(layout) = ui.app_menu_layout() else {
        return;
    };
    let p = ui.progress(now) as i32;
    let saved = (c.offset_y, c.opacity);
    c.opacity = (i32::from(saved.1) * p / 1024) as u8;
    let icon = layout.icon;
    c.circle(
        icon.x + icon.w / 2,
        icon.y + icon.h / 2,
        icon.w / 2 + 6,
        0,
        70,
    );
    c.circle(
        icon.x + icon.w / 2,
        icon.y + icon.h / 2,
        icon.w / 2 + 3,
        INK,
        45,
    );
    application_icon(
        c,
        ui,
        Rect::new(icon.x - 2, icon.y - 2, icon.w + 4, icon.h + 4),
        app,
        false,
        Some(b),
    );
    c.offset_y += if layout.below { -1 } else { 1 } * (1024 - p) * 8 / 1024;
    let r = layout.panel;
    Material::Overlay.paint(c, r, 22, Some(b), ui.high_contrast);
    fitted(
        c,
        r.x + 20,
        r.y + 18,
        r.w - 80,
        ui.app_label(app),
        Font::Label,
        INK,
    );
    let close = layout.close();
    icons::draw(c, Icon::Close, close.x + 13, close.y + 13, 18, SECONDARY);
    c.round_rect(Rect::new(r.x + 16, r.y + 54, r.w - 32, 1), 0, SECONDARY, 30);
    for i in 0..layout.count {
        let Some(action) = ui.app_menu_action(i) else {
            continue;
        };
        let row = layout.row(i).expect("bounded row");
        let enabled = ui.app_menu_enabled(action);
        let active = ui
            .app_menu
            .as_ref()
            .is_some_and(|m| m.highlighted == Some(action));
        let color = if !enabled {
            MUTED
        } else if action == AppMenuAction::Uninstall {
            RED
        } else {
            INK
        };
        let (icon, label) = match action {
            AppMenuAction::Folder => (Icon::Folder, ui.tr("Créer un dossier")),
            AppMenuAction::Open => (Icon::Arrow, ui.tr("Ouvrir")),
            AppMenuAction::Close => (Icon::Close, ui.tr("Fermer")),
            AppMenuAction::Favorite => (
                Icon::Star,
                if ui.desktop.favorite(app) {
                    ui.tr("Retirer des favoris")
                } else if enabled {
                    ui.tr("Ajouter aux favoris")
                } else {
                    ui.tr("Favoris complets")
                },
            ),
            AppMenuAction::Privacy => (Icon::Shield, ui.tr("Confidentialité")),
            AppMenuAction::Uninstall => (Icon::Trash, ui.tr("Désinstaller")),
        };
        let tint = if action == AppMenuAction::Uninstall {
            RED
        } else {
            MINT
        };
        c.circle(
            row.x + 26,
            row.y + 28,
            18,
            tint,
            if !enabled {
                8
            } else if active {
                62
            } else {
                19
            },
        );
        icons::draw(
            c,
            icon,
            row.x + 16,
            row.y + 18,
            20,
            if active { tint } else { color },
        );
        fitted(
            c,
            row.x + 56,
            row.y + 20,
            row.w - 72,
            label,
            Font::Body,
            if active { tint } else { color },
        );
        if action == AppMenuAction::Uninstall {
            c.round_rect(Rect::new(row.x + 12, row.y, row.w - 24, 1), 0, RED, 36);
        }
        if active {
            c.circle(row.x + row.w - 12, row.y + 28, 2, tint, 230);
        }
    }
    c.offset_y = saved.0;
    c.opacity = saved.1;
}
