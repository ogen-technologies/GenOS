//! One trusted overlay; CPU and GPU use this same painter and source clip.
use super::*;
pub(super) fn draw(c: &mut Canvas<'_>, ui: &UiState, b: crate::Backdrop<'_>, now: u64) {
    let Some(review) = ui.project_review() else {
        return;
    };
    let g = layout::project_review::layout(ui.handedness());
    let (original, clip) = (c.opacity, c.clip());
    c.opacity = (u16::from(original)
        * u16::from(ui.project_review.alpha(
            now,
            ui.reduced_motion || ui.graphics_mode().minimal_motion(),
        ))
        / 255) as u8;
    c.round_rect(layout::CANVAS, 0, 0, 104);
    Material::Overlay.paint(c, g.panel, 24, Some(b), ui.high_contrast);
    fitted(
        c,
        g.title.x,
        g.title.y + 10,
        g.title.w,
        ui.language()
            .choose("Autoriser une opération", "Allow an operation"),
        Font::Title,
        INK,
    );
    back_button(c, g.back, false);
    application_icon(
        c,
        ui,
        Rect::new(g.source.x, g.source.y, 28, 28),
        review.app,
        false,
        Some(b),
    );
    fitted(
        c,
        g.source.x + 40,
        g.source.y + 4,
        g.source.w - 40,
        ui.app_label(review.app),
        Font::Label,
        SECONDARY,
    );
    c.clip_content(g.content);
    let (mut y, x, w) = (
        g.content.y - ui.project_review.scroll.offset(),
        g.content.x,
        g.content.w,
    );
    c.text(
        x,
        y,
        ui.language().choose("Destination", "Destination"),
        Font::Small,
        SECONDARY,
    );
    y += 24;
    let h = flow_text_height(review.host.as_str(), w, Font::Body);
    flow_text(
        c,
        Rect::new(x, y, w, h),
        review.host.as_str(),
        Font::Body,
        INK,
    );
    y += h + 16;
    c.text(
        x,
        y,
        ui.language().choose("Connexion", "Connection"),
        Font::Small,
        SECONDARY,
    );
    y += 22;
    label(
        c,
        x,
        y,
        format_args!("{} · port {}", review.transport.label(), review.port),
        Font::Body,
        INK,
    );
    y += 24;
    c.text(
        x,
        y,
        if review.tls {
            ui.language()
                .choose("Chiffrée avec TLS", "Encrypted with TLS")
        } else {
            ui.language().choose(
                "Sans chiffrement du transport",
                "Transport is not encrypted",
            )
        },
        Font::Small,
        if review.tls { MINT } else { AMBER },
    );
    y += 32;
    c.text(
        x,
        y,
        ui.language().choose("Opération", "Operation"),
        Font::Small,
        SECONDARY,
    );
    y += 22;
    let h = flow_text_height(review.operation.as_str(), w, Font::Body);
    flow_text(
        c,
        Rect::new(x, y, w, h),
        review.operation.as_str(),
        Font::Body,
        INK,
    );
    y += h + 16;
    c.text(
        x,
        y,
        ui.language()
            .choose("Données transmises", "Transmitted data"),
        Font::Small,
        SECONDARY,
    );
    y += 22;
    let h = flow_text_height(review.input_summary.as_str(), w, Font::Small);
    flow_text(
        c,
        Rect::new(x, y, w, h),
        review.input_summary.as_str(),
        Font::Small,
        INK,
    );
    y += h + 20;
    label(
        c,
        x,
        y,
        format_args!(
            "{} {}",
            ui.language()
                .choose("Révision du projet", "Project revision"),
            review.project_revision
        ),
        Font::Caption,
        SECONDARY,
    );
    y += 22;
    label(
        c,
        x,
        y,
        format_args!(
            "{} {}",
            ui.language().choose("Requête", "Request"),
            review.request_id
        ),
        Font::Caption,
        SECONDARY,
    );
    y += 28;
    fitted(
        c,
        x,
        y,
        w,
        if ui.project_review.pending {
            ui.language()
                .choose("Validation de la décision…", "Validating decision…")
        } else if ui.project_review.failed {
            ui.language().choose(
                "Décision non transmise. Réessayez.",
                "Decision not sent. Try again.",
            )
        } else {
            ui.language().choose(
                "Pour cette opération uniquement.",
                "For this operation only.",
            )
        },
        Font::Small,
        SECONDARY,
    );
    c.set_clip(clip);
    for (allowed, r, text) in [
        (false, g.refuse, ui.language().choose("Refuser", "Deny")),
        (true, g.allow, ui.language().choose("Autoriser", "Allow")),
    ] {
        Material::Control.paint(c, r, 14, Some(b), ui.high_contrast);
        let color = if allowed { MINT } else { SECONDARY };
        if ui.project_review.selected == Some(allowed) && !ui.project_review.pending {
            c.round_rect(r.inset(2), 12, color, 28);
        }
        centered_fitted(
            c,
            r,
            text,
            Font::Label,
            if ui.project_review.pending {
                MUTED
            } else {
                color
            },
        );
    }
    c.opacity = original;
}
