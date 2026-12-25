//! MMS details borrow a bounded projection. No URL, decoder or blob I/O here.
use super::*;
use gen_app_contract::communication::{HistoryState, MmsCommand, MmsDetail};
fn summary_height(detail: &MmsDetail, width: i32) -> i32 {
    136 + crate::components::flow_text_height(detail.subject.as_str(), width - 32, Font::Body)
}
fn row(area: Rect, index: usize, offset: i32) -> Rect {
    Rect::new(area.x, area.y + index as i32 * 88 - offset, area.w, 80)
}
fn action_rect(area: Rect) -> Rect {
    Rect::new(area.x + 12, area.y + 12, area.w - 24, 52)
}
pub(crate) fn height(detail: &MmsDetail, width: i32) -> i32 {
    summary_height(detail, width)
        + 12
        + if let Some(preview) = detail.preview.as_ref() {
            188 + crate::components::flow_text_height(preview.text.as_str(), width - 32, Font::Body)
        } else {
            88 * detail.parts.iter().flatten().count().max(1) as i32
        }
}
fn preview_button(area: Rect, right: bool) -> Rect {
    Rect::new(
        area.x + if right { area.w / 2 + 4 } else { 12 },
        area.y + 12,
        area.w / 2 - 16,
        52,
    )
}
pub(crate) fn draw(
    c: &mut Canvas<'_>,
    ui: &UiState,
    detail: &MmsDetail,
    area: Rect,
    b: crate::Backdrop<'_>,
) {
    let top = Rect::new(
        area.x,
        area.y - ui.communication_scroll_offset(),
        area.w,
        summary_height(detail, area.w),
    );
    if top.y + top.h > area.y && top.y < area.y + area.h {
        Material::Card.paint(c, top, 22, Some(b), ui.high_contrast);
        fitted(
            c,
            top.x + 16,
            top.y + 16,
            top.w - 32,
            ui.language()
                .choose("Message multimédia", "Multimedia message"),
            Font::Label,
            INK,
        );
        let (fr, en) = super::communication_history::label(
            detail.state,
            gen_app_contract::communication::HistoryKind::IncomingMms,
        );
        fitted(
            c,
            top.x + 16,
            top.y + 46,
            top.w - 32,
            ui.language().choose(fr, en),
            Font::Small,
            SECONDARY,
        );
        let from = ui
            .communication
            .projection
            .history
            .as_ref()
            .and_then(|p| p.entries.iter().flatten().find(|e| e.id == detail.id));
        if let Some(entry) = from {
            let metadata = super::communication_history::metadata(entry, ui);
            fitted(
                c,
                top.x + 16,
                top.y + 96,
                top.w - 32,
                metadata.as_str(),
                Font::Small,
                SECONDARY,
            );
            fitted(
                c,
                top.x + 16,
                top.y + 70,
                top.w - 32,
                entry.number.as_str(),
                Font::Small,
                SECONDARY,
            );
        }
        crate::components::flow_text(
            c,
            Rect::new(top.x + 16, top.y + 128, top.w - 32, top.h - 128),
            detail.subject.as_str(),
            Font::Body,
            INK,
        );
    }
    let content = Rect::new(
        area.x,
        top.y + top.h + 12,
        area.w,
        (area.y + area.h - top.y - top.h - 12).max(0),
    );
    if let Some(preview) = detail.preview.as_ref() {
        let head = Rect::new(content.x, content.y, content.w, 76);
        if head.y + head.h > area.y && head.y < area.y + area.h {
            let back = preview_button(head, false);
            let next = preview_button(head, true);
            for (rect, label, enabled) in [
                (
                    back,
                    ui.language().choose("Pièces jointes", "Attachments"),
                    true,
                ),
                (
                    next,
                    ui.language().choose("Suite du texte", "Next text page"),
                    preview.next.is_some(),
                ),
            ] {
                Material::Control.paint(c, rect, 18, Some(b), ui.high_contrast);
                fitted(
                    c,
                    rect.x + 12,
                    rect.y + 18,
                    rect.w - 24,
                    label,
                    Font::Small,
                    if enabled { INK } else { MUTED },
                );
            }
        }
        let body = Rect::new(
            content.x,
            content.y + 84,
            content.w,
            136 + crate::components::flow_text_height(
                preview.text.as_str(),
                content.w - 32,
                Font::Body,
            ),
        );
        if body.y + body.h > area.y && body.y < area.y + area.h {
            Material::Card.paint(c, body, 22, Some(b), ui.high_contrast);
            let name = detail
                .parts
                .iter()
                .flatten()
                .find(|p| p.index == preview.part)
                .map(|p| p.name.as_str())
                .filter(|n| !n.is_empty())
                .unwrap_or("Texte");
            fitted(
                c,
                body.x + 16,
                body.y + 16,
                body.w - 32,
                name,
                Font::Label,
                INK,
            );
            if let Some(error) = preview.error {
                let (fr, en) = if error == gen_app_contract::AppError::Unsupported {
                    (
                        "Format ou encodage non pris en charge",
                        "Format or encoding unsupported",
                    )
                } else {
                    super::communication_history::error_label(error)
                };
                paragraph(
                    c,
                    Rect::new(body.x + 16, body.y + 52, body.w - 32, 96),
                    ui.language().choose(fr, en),
                    Font::Body,
                    SECONDARY,
                );
            } else {
                crate::components::flow_text(
                    c,
                    Rect::new(body.x + 16, body.y + 52, body.w - 32, body.h - 68),
                    preview.text.as_str(),
                    Font::Body,
                    INK,
                );
            }
        }
        return;
    }
    if detail.parts.iter().all(Option::is_none) {
        let r = row(content, 0, 0);
        if r.y + r.h > area.y && r.y < area.y + area.h {
            Material::Card.paint(c, r, 22, Some(b), ui.high_contrast);
            if detail.can_retrieve {
                let button = action_rect(r);
                fitted(
                    c,
                    button.x,
                    button.y + 4,
                    button.w,
                    ui.language()
                        .choose("Télécharger les pièces jointes", "Download attachments"),
                    Font::Label,
                    INK,
                );
                fitted(
                    c,
                    button.x,
                    button.y + 32,
                    button.w,
                    detail.network.as_str(),
                    Font::Small,
                    SECONDARY,
                );
            } else {
                fitted(
                    c,
                    r.x + 16,
                    r.y + 16,
                    r.w - 32,
                    ui.language().choose(
                        if detail.state == HistoryState::PendingDownload {
                            "Téléchargement non disponible"
                        } else {
                            "Aucune pièce disponible"
                        },
                        if detail.state == HistoryState::PendingDownload {
                            "Download unavailable"
                        } else {
                            "No attachment available"
                        },
                    ),
                    Font::Label,
                    INK,
                );
                fitted(
                    c,
                    r.x + 16,
                    r.y + 46,
                    r.w - 32,
                    ui.language().choose(
                        "Un profil opérateur autorisé est nécessaire",
                        "An authorized carrier profile is required",
                    ),
                    Font::Small,
                    SECONDARY,
                );
            }
        }
        return;
    }
    for (i, part) in detail.parts.iter().flatten().enumerate() {
        let r = row(content, i, 0);
        if r.y + r.h <= area.y || r.y >= area.y + area.h {
            continue;
        }
        Material::Card.paint(c, r, 22, Some(b), ui.high_contrast);
        icons::draw(
            c,
            Icon::Message,
            r.x + 16,
            r.y + 24,
            24,
            if part.text_preview { MINT } else { SECONDARY },
        );
        fitted(
            c,
            r.x + 54,
            r.y + 14,
            r.w - 70,
            if part.name.is_empty() {
                ui.language().choose("Pièce jointe", "Attachment")
            } else {
                part.name.as_str()
            },
            Font::Label,
            INK,
        );
        use core::fmt::Write;
        let mut meta = Text::default();
        let _ = write!(
            meta,
            "{} · {} {}",
            part.media_type.as_str(),
            part.bytes,
            ui.language().choose("octets", "bytes")
        );
        fitted(
            c,
            r.x + 54,
            r.y + 40,
            r.w - 70,
            meta.as_str(),
            Font::Small,
            SECONDARY,
        );
        if !part.text_preview {
            fitted(
                c,
                r.x + 54,
                r.y + 60,
                r.w - 70,
                ui.language()
                    .choose("Aperçu non pris en charge", "Preview unsupported"),
                Font::Small,
                SECONDARY,
            );
        }
    }
}
pub(crate) fn hit(ui: &UiState, detail: &MmsDetail, area: Rect, x: i32, y: i32) -> Option<Action> {
    if ui.communication_loading() || !area.contains(x, y) {
        return None;
    }
    let content = Rect::new(
        area.x,
        area.y + summary_height(detail, area.w) + 12 - ui.communication_scroll_offset(),
        area.w,
        area.h,
    );
    let command = if let Some(preview) = detail.preview.as_ref() {
        if preview_button(content, false).contains(x, y) {
            MmsCommand::ClosePart { id: detail.id }
        } else if preview_button(content, true).contains(x, y) {
            MmsCommand::ReadPart {
                id: detail.id,
                revision: detail.revision,
                part: preview.part,
                offset: preview.next?,
            }
        } else {
            return None;
        }
    } else if detail.can_retrieve && action_rect(row(content, 0, 0)).contains(x, y) {
        MmsCommand::Retrieve {
            id: detail.id,
            revision: detail.revision,
        }
    } else {
        let part = detail
            .parts
            .iter()
            .flatten()
            .enumerate()
            .find(|(i, p)| p.text_preview && row(content, *i, 0).contains(x, y))?
            .1;
        MmsCommand::ReadPart {
            id: detail.id,
            revision: detail.revision,
            part: part.index,
            offset: 0,
        }
    };
    Some(Action::CommunicationMms(command))
}
