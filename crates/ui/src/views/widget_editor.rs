//! Direct choices around the actual widget renderer, with no duplicate preview state.
use super::*;
use crate::layout::widget_editor::{ACCENTS, EditorLayout};

pub(super) fn draw(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    index: usize,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    let opacity = c.opacity;
    let p = ui.widget_tags_progress(now);
    if p < 1024 {
        c.opacity = (i32::from(opacity) * (1024 - p) / 1024) as u8;
        customize(c, ui, shell, index, now, b);
    }
    if p > 0 {
        c.opacity = (i32::from(opacity) * p / 1024) as u8;
        tags(c, ui, now, b);
    }
    c.opacity = opacity;
}
fn customize(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    index: usize,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    let Some(widget) = ui.desktop.widgets().items().get(index).copied().flatten() else {
        return;
    };
    let l = EditorLayout::new(crate::HEIGHT as i32, widget.span);
    Material::Overlay.paint(c, l.panel, 28, Some(b), ui.high_contrast);
    fitted(
        c,
        40,
        l.panel.y + 23,
        336,
        ui.tr("PERSONNALISER"),
        Font::Small,
        MINT,
    );
    fitted(
        c,
        40,
        l.panel.y + 51,
        336,
        shell.field_name(widget.field),
        Font::Title,
        INK,
    );
    round_button(c, l.close, Icon::Close, SECONDARY, false);
    let mut preview = l.preview;
    preview.h = if widget.height == 1 { 92 } else { 146 };
    super::widgets::preview(c, ui, shell, &widget, preview, now, b);
    for (title, y) in [("Couleur", 272), ("Affichage", 358), ("Format", 444)] {
        c.text(40, l.panel.y + y, ui.tr(title), Font::Label, SECONDARY);
    }
    for (i, color) in ACCENTS.into_iter().enumerate() {
        let name = match color {
            Accent::Mint => "Menthe",
            Accent::Lavender => "Lavande",
            Accent::Amber => "Ambre",
        };
        choice(
            c,
            ui,
            l.choice(0, i, 3),
            ui.tr(name),
            accent(color),
            widget.accent == color,
        );
    }
    if widget.presentation == Presentation::Text {
        choice(c, ui, l.choice(1, 0, 1), ui.tr("Texte"), MINT, true);
    } else {
        for (i, (style, title)) in [
            (Presentation::Metric, "Valeur"),
            (Presentation::Gauge, "Jauge / 100"),
        ]
        .into_iter()
        .enumerate()
        {
            choice(
                c,
                ui,
                l.choice(1, i, 2),
                ui.tr(title),
                MINT,
                widget.presentation == style,
            );
        }
    }
    for (i, (title, span, height)) in [
        ("Mini", 1, 1),
        ("Plat", 2, 1),
        ("Carré", 2, 2),
        ("Large", 4, 2),
    ]
    .into_iter()
    .enumerate()
    {
        choice(
            c,
            ui,
            l.choice(2, i, 4),
            ui.tr(title),
            MINT,
            widget.span == span && widget.height == height,
        );
    }
    choice(c, ui, l.remove, ui.tr("Retirer"), RED, false);
    choice(c, ui, l.done, ui.tr("Terminé"), MINT, true);
    let r = l.tags(widget.stack != 0);
    Material::Control.paint(c, r, 18, Some(b), ui.high_contrast);
    let mut label = Text::default();
    use core::fmt::Write;
    for word in widget.tags.iter() {
        let _ = write!(label, "#{word} ");
    }
    fitted(
        c,
        r.x + 14,
        r.y + 13,
        r.w - 58,
        if label.as_str().is_empty() {
            ui.tr("Ajouter des tags")
        } else {
            label.as_str()
        },
        Font::Label,
        INK,
    );
    icons::draw(c, Icon::Plus, r.x + r.w - 32, r.y + 12, 20, MINT);
    if widget.stack != 0 {
        choice(c, ui, l.unstack(), "Sortir de la pile", MINT, false);
    }
}

fn tags(c: &mut Canvas<'_>, ui: &UiState, now: u64, b: crate::Backdrop<'_>) {
    let Some(editor) = ui.widget_tags_editor() else {
        return;
    };
    let Some(widget) = ui.desktop.widgets().items()[editor.slot] else {
        return;
    };
    let l = crate::layout::widget_editor::TagsLayout::new(ui.handedness());
    Material::Overlay.paint(c, l.panel, 28, Some(b), ui.high_contrast);
    fitted(
        c,
        l.heading.x,
        l.heading.y + 9,
        l.heading.w - 64,
        ui.tr("Tags"),
        Font::Title,
        INK,
    );
    back_button(c, l.back, false);
    use core::fmt::Write;
    let mut count = Text::default();
    let _ = write!(
        count,
        "{} / {}",
        widget.tags.len(),
        gen_desktop::widgets::tags::CAPACITY
    );
    c.text(
        l.heading.x + l.heading.w - 52,
        l.heading.y + 14,
        count.as_str(),
        Font::Small,
        SECONDARY,
    );
    for (i, word) in widget.tags.iter().enumerate() {
        tag_chip(
            c,
            l.selected(i, ui.handedness()),
            word,
            true,
            ui.widget_tag_remove_action(i)
                .is_some_and(|action| ui.pressed(action)),
            Some(b),
            ui.high_contrast,
        );
    }
    if widget.tags.is_empty() {
        c.text(40, l.panel.y + 86, ui.tr("Aucun tag"), Font::Label, MUTED);
    }
    Material::Inset.paint(c, l.input, 18, Some(b), ui.high_contrast);
    let (start, end) = layout::text_window(&editor.draft, l.text.w);
    let text = if editor.draft.as_str().is_empty() {
        ui.tr("Nouveau tag…")
    } else {
        &editor.draft.as_str()[start..end]
    };
    let clip = c.clip();
    c.clip_content(l.text);
    c.text(
        l.text.x,
        l.text.y,
        text,
        Font::Body,
        if editor.draft.as_str().is_empty() {
            MUTED
        } else {
            INK
        },
    );
    if editor.open && ui.keyboard.caret_visible(now) {
        let x = l.text.x
            + crate::typography::width(
                &editor.draft.as_str()[start..editor.draft.cursor()],
                Font::Body,
            );
        c.round_rect(
            Rect::new(x, l.text.y + 1, 2, Font::Body.height() - 2),
            1,
            MINT,
            240,
        );
    }
    c.set_clip(clip);
    round_button(
        c,
        l.add,
        Icon::Plus,
        if ui.widget_tag_has_draft() {
            MINT
        } else {
            MUTED
        },
        ui.pressed(Action::AddWidgetTag),
    );
    if let Some(error) = editor.error {
        let text = match error {
            gen_desktop::widgets::tags::Error::Invalid => "Un mot court, sans espace.",
            gen_desktop::widgets::tags::Error::Duplicate => "Ce tag est déjà présent.",
            gen_desktop::widgets::tags::Error::Capacity => "Tags trop longs ou trop nombreux.",
        };
        centered_fitted(c, l.error, ui.tr(text), Font::Caption, AMBER);
    }
    if ui
        .widget_tag_suggestion(0, crate::search_layout::TagScope::Editor)
        .is_some()
    {
        c.text(
            40,
            l.panel.y + 258,
            ui.tr("Tags existants"),
            Font::Small,
            SECONDARY,
        );
    }
    for i in 0..gen_desktop::widgets::tags::COMPLETIONS {
        if let Some(reference) = ui.widget_tag_suggestion(i, crate::search_layout::TagScope::Editor)
            && let Some(word) = ui.widget_tag_word(reference)
        {
            tag_chip(
                c,
                l.suggestion(i, ui.handedness()),
                word,
                false,
                ui.widget_tag_choice(i, crate::search_layout::TagScope::Editor)
                    .is_some_and(|(_, action)| ui.pressed(action)),
                Some(b),
                ui.high_contrast,
            );
        }
    }
}

fn choice(c: &mut Canvas<'_>, ui: &UiState, r: Rect, text: &str, color: u32, selected: bool) {
    Material::Control.paint(c, r, 16, None, ui.high_contrast);
    if selected {
        c.round_rect(
            r.inset(1),
            15,
            color,
            if ui.high_contrast { 55 } else { 28 },
        );
        icons::draw(c, Icon::Check, r.x + 10, r.y + 15, 18, color);
    }
    centered_fitted(
        c,
        Rect::new(r.x + 30, r.y, r.w - 38, r.h),
        text,
        Font::Label,
        if selected { INK } else { color },
    );
}
