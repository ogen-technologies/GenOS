//! A single search control expands in its launcher's context.
use super::*;
use gen_desktop::search::{Mode as SearchMode, Response, Status, Target};

/// Collapsed and expanded PC search share the same material, glyph and pose.
pub(super) fn desktop_trigger(c: &mut Canvas<'_>, ui: &UiState, now: u64, b: crate::Backdrop<'_>) {
    desktop_field(c, ui, ui.desktop_header_search(now), b);
}
fn desktop_field(
    c: &mut Canvas<'_>,
    ui: &UiState,
    h: layout::desktop::HeaderSearch,
    b: crate::Backdrop<'_>,
) {
    Material::Control.paint(c, h.field, h.field.h / 2, Some(b), ui.high_contrast);
    if ui.pressed(Action::Search) || ui.desktop_hovered(Action::Search, h.field) {
        c.round_rect(h.field.inset(1), h.field.h / 2 - 1, MINT, 18);
    }
    let color = crate::raster::blend(SECONDARY, MINT, (h.progress * 255 / 1024) as u8);
    icons::draw(c, Icon::Search, h.icon.x, h.icon.y, h.icon.w, color);
}

pub(crate) fn inline(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    inline_at(c, ui, shell, now, b, ui.search_layout(now));
}
pub(crate) fn inline_at(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    now: u64,
    b: crate::Backdrop<'_>,
    l: crate::search_layout::SearchLayout,
) {
    let p = l.progress;
    let opacity = c.opacity;
    c.opacity = (i32::from(opacity) * p / 1024) as u8;
    if ui.search_replaces_content() {
        results(c, ui, shell, l, now, b);
    }
    c.opacity = opacity;
    if layout::desktop::ENABLED {
        let header = ui.desktop_header_search(now);
        let clip = c.clip();
        c.clip_content(l.field);
        desktop_field(c, ui, header, b);
        c.opacity = (u16::from(opacity) * u16::from(header.details_alpha()) / 255) as u8;
        if c.opacity > 0 {
            input(c, ui, l.text, now);
            super::desktop_shell::keyboard_button(c, ui, now);
            if ui.pressed(Action::CloseSearch) || ui.desktop_hovered(Action::CloseSearch, l.close) {
                c.round_rect(l.close.inset(4), 8, SECONDARY, 18);
            }
            icons::draw(c, Icon::Close, l.close.x + 9, l.close.y + 9, 18, SECONDARY);
        }
        c.set_clip(clip);
    } else {
        Material::Overlay.paint(c, l.field, l.field.h / 2, Some(b), ui.high_contrast);
        icons::draw(c, Icon::Search, l.icon.x, l.icon.y, l.icon.w, MINT);
        c.opacity = (i32::from(opacity) * l.expansion / 1024) as u8;
        input(c, ui, l.text, now);
        icons::draw(
            c,
            Icon::Close,
            l.close.x + 11,
            l.close.y + 11,
            18,
            SECONDARY,
        );
    }
    if l.widget_results {
        for i in 0..gen_desktop::widgets::tags::COMPLETIONS {
            if let Some(reference) =
                ui.widget_tag_suggestion(i, crate::search_layout::TagScope::Search)
                && let Some(word) = ui.widget_tag_word(reference)
            {
                tag_chip(
                    c,
                    l.tag_completion(i),
                    word,
                    false,
                    ui.widget_tag_choice(i, crate::search_layout::TagScope::Search)
                        .is_some_and(|(_, action)| ui.pressed(action)),
                    Some(b),
                    ui.high_contrast,
                );
            }
        }
    }
    c.opacity = opacity;
}
fn results(
    c: &mut Canvas<'_>,
    ui: &UiState,
    shell: &Shell,
    l: crate::search_layout::SearchLayout,
    now: u64,
    b: crate::Backdrop<'_>,
) {
    let clip = c.clip();
    c.clip_content(l.results);
    match ui.search.response() {
        Some(Response::Answer(answer)) => {
            paragraph(c, l.results.inset(4), answer.as_str(), Font::Body, INK);
        }
        Some(Response::Suggestions(items)) => {
            for (i, item) in items.iter().enumerate() {
                let Some(item) = item else { continue };
                let r = l.suggestion(i);
                let title = match item.target {
                    Target::Application(id) if ui.catalog_item(id).is_some() => {
                        application_icon(
                            c,
                            ui,
                            Rect::new(r.x, r.y + 4, 32, 32),
                            id,
                            false,
                            Some(b),
                        );
                        ui.app_label(id)
                    }
                    Target::Service(_) => {
                        icons::draw(c, Icon::Cloud, r.x + 4, r.y + 8, 24, LAVENDER);
                        item.title.as_str()
                    }
                    _ => continue,
                };
                fitted(c, r.x + 44, r.y + 2, r.w - 48, title, Font::Label, INK);
                fitted(
                    c,
                    r.x + 44,
                    r.y + 24,
                    r.w - 48,
                    item.detail.as_str(),
                    Font::Small,
                    MUTED,
                );
            }
        }
        None => {
            let count = ui.local_search_count();
            if count > 0 {
                for i in l.visible_results(count) {
                    let Some(result) = ui.local_result(i) else {
                        continue;
                    };
                    let r = l.result(i, count);
                    if l.widget_results {
                        if let Action::SearchSelection(crate::search_layout::Selection {
                            target: crate::search_layout::LocalTarget::Widget { index, .. },
                            ..
                        }) = result.action
                            && let Some(widget) = ui.desktop.widgets().items()[usize::from(index)]
                        {
                            super::widgets::preview(c, ui, shell, &widget, r.inset(4), now, b);
                        }
                        continue;
                    }
                    let icon = Rect::new(r.x + (r.w - 56) / 2, r.y, 56, 56);
                    if let Some(app) = result.application {
                        application_icon(c, ui, icon, app, ui.pressed(result.action), Some(b));
                    } else {
                        round_button(c, icon, Icon::Search, MINT, ui.pressed(result.action));
                    }
                    if result.detail.is_empty() {
                        launcher::app_label(
                            c,
                            Rect::new(r.x + 4, r.y + 64, r.w - 8, 34),
                            result.label,
                        );
                    } else {
                        centered_fitted(
                            c,
                            Rect::new(r.x + 4, r.y + 60, r.w - 8, 20),
                            result.label,
                            Font::Caption,
                            INK,
                        );
                        centered_fitted(
                            c,
                            Rect::new(r.x + 4, r.y + 82, r.w - 8, 16),
                            result.detail,
                            Font::Small,
                            SECONDARY,
                        );
                    }
                }
            } else {
                let status = match ui.search_status() {
                    Status::Pending => ui.tr("Recherche…"),
                    Status::Failed(gen_desktop::account::CloudError::LocalOnly) => {
                        ui.tr("Mode local · aucun envoi")
                    }
                    Status::Failed(gen_desktop::account::CloudError::NotConnected) => {
                        ui.tr("Compte non connecté")
                    }
                    Status::Failed(_) => ui.tr("Service indisponible"),
                    _ if !ui.search_query().as_str().trim().is_empty()
                        && ui.search_mode() == SearchMode::Simple =>
                    {
                        ui.tr("Aucun résultat local")
                    }
                    _ => "",
                };
                centered_fitted(
                    c,
                    Rect::new(
                        l.results.x,
                        l.results.y + (l.results.h - 28) / 2,
                        l.results.w,
                        28,
                    ),
                    status,
                    Font::Caption,
                    MUTED,
                );
            }
        }
    }
    c.set_clip(clip);
}
fn input(c: &mut Canvas<'_>, ui: &UiState, text: Rect, now: u64) {
    let (start, end) = layout::query_window(ui.search_query(), text.w);
    let shown = if ui.search_query().as_str().is_empty() {
        match ui.search_mode() {
            SearchMode::Simple => ui.tr(match ui.search.context() {
                gen_desktop::search::SearchContext::Home => "Rechercher…",
                gen_desktop::search::SearchContext::Applications(Some(_)) => {
                    "Rechercher dans ce dossier…"
                }
                gen_desktop::search::SearchContext::Applications(None) => {
                    "Rechercher une application…"
                }
                gen_desktop::search::SearchContext::Widgets => "Filtrer par tags…",
                gen_desktop::search::SearchContext::Communication(_) => {
                    "Rechercher dans Communication…"
                }
            }),
            SearchMode::Assistant => ui.tr("Demander à l’IA…"),
        }
    } else {
        &ui.search_query().as_str()[start..end]
    };
    let clip = c.clip();
    c.clip_content(text);
    if layout::desktop::ENABLED && ui.search_query().as_str().is_empty() {
        fitted(c, text.x, text.y, text.w, shown, Font::Body, MUTED);
    } else {
        c.text(
            text.x,
            text.y,
            shown,
            Font::Body,
            if ui.search_query().as_str().is_empty() {
                MUTED
            } else {
                INK
            },
        );
    }
    if ui.search_active() && ui.keyboard.caret_visible(now) {
        let caret = text.x
            + crate::typography::width(
                &ui.search_query().as_str()[start..ui.search_query().cursor()],
                Font::Body,
            );
        c.round_rect(
            Rect::new(caret, text.y + 1, 2, Font::Body.height() - 2),
            1,
            MINT,
            240,
        );
    }
    c.set_clip(clip);
}
