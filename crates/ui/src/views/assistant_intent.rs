//! Local assistant status remains inside the native Settings window.
use super::*;
use gen_system::assistant::intent::{Phase, Source};
pub(super) fn draw(c: &mut Canvas<'_>, ui: &UiState, area: Rect, origin: i32, now: u64) {
    let g = layout::assistant_intent::layout(ui, area, origin);
    let tr = |fr, en| ui.language().choose(fr, en);
    let projection = ui.assistant_intent_projection();
    let phase = projection.map_or(Phase::Unavailable, |p| p.phase);
    let state = if ui.assistant_intent.error == Some(gen_system::Error::Busy) {
        tr(
            "Demande non transmise. Réessayez.",
            "Request not sent. Try again.",
        )
    } else if ui.assistant_intent_pending() {
        tr("Demande en cours…", "Request pending…")
    } else {
        match phase {
            Phase::Input => tr(
                "Décrivez une intention. Aucune écoute active.",
                "Describe an intention. Microphone is off.",
            ),
            Phase::Routing | Phase::Working => tr("Traitement local en cours…", "Working locally…"),
            Phase::Review => tr(
                "Vérifiez cette opération avant de l’autoriser.",
                "Review this operation before allowing it.",
            ),
            Phase::AwaitingContext => tr(
                "Le contexte actuel doit être actualisé.",
                "The current context needs a refresh.",
            ),
            Phase::SuspendedBudget => tr(
                "Traitement suspendu par le budget de ressources.",
                "Paused by the resource budget.",
            ),
            Phase::Cancelling => tr("Annulation en cours…", "Cancelling…"),
            Phase::Complete => tr("Réponse reçue.", "Response received."),
            Phase::Failed => tr(
                "Traitement interrompu. Vous pouvez réessayer.",
                "Stopped. You can try again.",
            ),
            _ => tr(
                "Aucun moteur local admis. La recherche reste disponible.",
                "No local engine admitted. Search remains available.",
            ),
        }
    };
    flow_text(c, g.status, state, Font::Small, SECONDARY);
    if g.question.h > 0 {
        use gen_system::assistant::intent::Purpose;
        for (mode, r, title) in [
            (Purpose::Question, g.question, tr("Question", "Question")),
            (Purpose::Change, g.change, tr("Modifier", "Change")),
        ] {
            Material::Control.paint(c, r, 14, None, ui.high_contrast);
            if ui.assistant_intent_purpose() == mode {
                c.round_rect(r.inset(1), 13, MINT, 22);
            }
            centered_fitted(
                c,
                r,
                title,
                Font::Label,
                if !ui.assistant_intent_accepts_input() {
                    MUTED
                } else if ui.assistant_intent_purpose() == mode {
                    MINT
                } else {
                    SECONDARY
                },
            );
        }
    }
    let (text, cursor, focused) = ui.assistant_intent_input();
    if g.input.h > 0 {
        Material::Inset.paint(c, g.input, 18, None, ui.high_contrast);
        crate::components::text_editor(
            c,
            g.input.inset(14),
            text,
            cursor,
            focused && ui.keyboard.caret_visible(now),
            tr("Que souhaitez-vous faire ?", "What would you like to do?"),
        );
        label(
            c,
            g.counter.x,
            g.counter.y,
            format_args!(
                "{} / 512 · {}",
                text.len(),
                match projection.map(|p| p.source) {
                    Some(Source::Studio { .. }) => "Studio",
                    _ => tr("Système", "System"),
                }
            ),
            Font::Caption,
            SECONDARY,
        );
    }
    for (r, title, enabled) in [
        (g.cancel, tr("Fermer", "Close"), true),
        (
            g.submit,
            if ui.assistant_intent_available() {
                tr("Envoyer", "Send")
            } else {
                tr("Actualiser", "Refresh")
            },
            !ui.assistant_intent_pending()
                && (!ui.assistant_intent_available() || ui.assistant_intent_can_submit()),
        ),
    ] {
        if r.h == 0 {
            continue;
        }
        Material::Control.paint(c, r, 14, None, ui.high_contrast);
        centered_fitted(c, r, title, Font::Label, if enabled { INK } else { MUTED });
    }
    if let Some(p) = projection {
        let mut y = g.progress.y;
        if p.task_count > 0 {
            label(
                c,
                g.progress.x,
                y,
                format_args!(
                    "{} / {} · {}",
                    p.completed,
                    p.task_count,
                    tr("étapes traitées", "steps processed")
                ),
                Font::Small,
                SECONDARY,
            );
            y += 32;
        }
        for row in p.rows.iter().flatten() {
            use gen_system::assistant::intent::Receipt as R;
            let (icon, color, receipt) = match row.receipt {
                Some(R::Read) => (Icon::Check, MINT, tr("Lecture confirmée", "Read confirmed")),
                Some(R::Navigated) => (
                    Icon::Check,
                    MINT,
                    tr("Navigation confirmée", "Navigation confirmed"),
                ),
                Some(R::Committed) => (
                    Icon::Check,
                    MINT,
                    tr("Modification confirmée", "Change confirmed"),
                ),
                Some(R::Denied) => (Icon::Close, SECONDARY, tr("Refusée", "Denied")),
                Some(R::Cancelled) => (Icon::Close, SECONDARY, tr("Annulée", "Cancelled")),
                Some(R::Indeterminate) => (
                    Icon::Activity,
                    AMBER,
                    tr("Résultat non confirmé", "Result unconfirmed"),
                ),
                Some(R::Failed) => (Icon::Close, RED, tr("Échec", "Failed")),
                None => (
                    Icon::Activity,
                    SECONDARY,
                    tr("Aucun reçu d’exécution", "No execution receipt"),
                ),
            };
            icons::draw(c, icon, g.progress.x, y + 2, 18, color);
            let h = flow_text_height(row.label.as_str(), g.progress.w - 32, Font::Small).max(22);
            flow_text(
                c,
                Rect::new(g.progress.x + 32, y, g.progress.w - 32, h),
                row.label.as_str(),
                Font::Small,
                INK,
            );
            c.text(g.progress.x + 32, y + h + 4, receipt, Font::Caption, color);
            y += h + 32;
        }
        flow_text(c, g.details, p.answer.as_str(), Font::Body, INK);
        if let Some(review) = p.review.as_ref() {
            let y = g.details.y + g.details.h;
            flow_text(
                c,
                Rect::new(g.details.x, y, g.details.w, g.deny.y - y - 12),
                review.label.as_str(),
                Font::Label,
                INK,
            );
            for (approved, r, title) in [
                (false, g.deny, tr("Refuser", "Deny")),
                (true, g.allow, tr("Autoriser", "Allow")),
            ] {
                Material::Control.paint(c, r, 14, None, ui.high_contrast);
                centered_fitted(
                    c,
                    r,
                    title,
                    Font::Label,
                    if ui.assistant_intent_pending() || approved && !review.complete {
                        MUTED
                    } else if approved {
                        MINT
                    } else {
                        SECONDARY
                    },
                );
            }
        }
    }
}
