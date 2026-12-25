//! Registry-backed rows share geometry and clipping with their touch targets.
use super::*;
use crate::layout::ListLayout;

pub(super) fn applications(c: &mut Canvas<'_>, ui: &UiState, b: crate::Backdrop<'_>, offset: i32) {
    let list = ListLayout::PANEL;
    let count = ui.app_count();
    let clip = c.clip();
    c.clip_content(list.viewport);
    for i in list.visible(count, offset) {
        let Some(id) = ui.installed_app(i) else {
            continue;
        };
        let Some(item) = ui.catalog_item(id) else {
            continue;
        };
        let r = list.row(i, offset);
        application_icon(
            c,
            ui,
            Rect::new(r.x + 10, r.y + 8, 48, 48),
            id,
            false,
            Some(b),
        );
        fitted(
            c,
            r.x + 76,
            r.y + 10,
            r.w - 112,
            item.name.as_str(),
            Font::Label,
            INK,
        );
        fitted(
            c,
            r.x + 76,
            r.y + 36,
            r.w - 112,
            if item.available {
                ui.tr("Installée")
            } else {
                ui.tr("Indisponible sur cet appareil")
            },
            Font::Small,
            MUTED,
        );
        icons::draw(c, Icon::Arrow, r.x + r.w - 25, r.y + 24, 16, SECONDARY);
    }
    c.set_clip(clip);
    list_scrollbar(c, list, count, offset);
}

pub(super) fn fields(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    app: Option<AppId>,
    adding: bool,
    offset: i32,
) {
    let list = ListLayout::PANEL;
    let fields = || {
        Field::ALL
            .into_iter()
            .chain(shell.declared_fields())
            .filter(|f| {
                app.is_none_or(|id| matches!(f, Field::Application(owner,_,_) if *owner == id))
            })
    };
    let count = fields().count();
    let visible = list.visible(count, offset);
    let clip = c.clip();
    c.clip_content(list.viewport);
    for (i, field) in fields().enumerate().skip(visible.start).take(visible.len()) {
        let r = list.row(i, offset);
        let on = shell.widget_shared(field);
        round_button(
            c,
            Rect::new(r.x + 10, r.y + 8, 48, 48),
            field_icon(field),
            if adding || on { MINT } else { MUTED },
            !adding && on,
        );
        fitted(
            c,
            r.x + 76,
            r.y + 9,
            r.w - 122,
            shell.field_name(field),
            Font::Label,
            INK,
        );
        let mut source = Text::default();
        use core::fmt::Write;
        let _ = write!(
            source,
            "{} · {}",
            shell.field_owner_name(field),
            if on {
                ui.tr("Partagé")
            } else {
                ui.tr("Privé")
            }
        );
        fitted(
            c,
            r.x + 76,
            r.y + 37,
            r.w - 122,
            source.as_str(),
            Font::Small,
            if on { MINT } else { MUTED },
        );
        if adding {
            icons::draw(c, Icon::Plus, r.x + r.w - 28, r.y + 24, 16, MINT);
        } else {
            toggle(c, r.x + r.w - 54, r.y + 19, on, MINT);
        }
    }
    if count == 0 {
        centered_fitted(
            c,
            Rect::new(40, 338, 400, 38),
            ui.tr("Aucune donnée publiée par cette app"),
            Font::Caption,
            MUTED,
        );
    }
    c.set_clip(clip);
    list_scrollbar(c, list, count, offset);
}
