//! Public system call surface: never renders a number, contact or private scene.
use super::*;
use gen_app_contract::telephony::{CallAction, CallState};
pub(super) fn draw(c: &mut Canvas<'_>, ui: &UiState, now: u64, b: crate::Backdrop<'_>) {
    if !ui.public_calls_visible() {
        return;
    }
    let l = layout::calls::Layout::new(ui, now);
    let opacity = c.opacity;
    let expanded = l.progress;
    if expanded > 0 {
        c.round_rect(layout::CANVAS, 0, DEEP, (expanded * 176 / 1024) as u8);
    }
    let compact = Rect::new(24, 72, crate::WIDTH as i32 - 48, 64);
    let surface = if expanded == 0 { compact } else { l.surface };
    if ui.navigation_spec().animation == crate::navigation::Animation::Fade && expanded > 0 {
        Material::Overlay.paint(c, compact, 28, Some(b), ui.high_contrast);
        c.opacity = (i32::from(opacity) * expanded / 1024) as u8;
    }
    Material::Overlay.paint(c, surface, 28, Some(b), ui.high_contrast);
    c.opacity = opacity;
    let clip = c.clip();
    c.clip_content(surface);
    if expanded < 1024 {
        c.opacity = (i32::from(opacity) * (1024 - expanded) / 1024) as u8;
        icons::draw(c, Icon::Call, compact.x + 18, compact.y + 18, 28, MINT);
        fitted(
            c,
            compact.x + 60,
            compact.y + 12,
            compact.w - 100,
            ui.language().choose("Appel mobile", "Mobile call"),
            Font::Label,
            INK,
        );
        fitted(
            c,
            compact.x + 60,
            compact.y + 36,
            compact.w - 100,
            ui.language()
                .choose("Touchez pour gérer l’appel", "Tap to manage call"),
            Font::Small,
            SECONDARY,
        );
    }
    c.opacity = (i32::from(opacity) * expanded / 1024) as u8;
    fitted(
        c,
        l.title.x,
        l.title.y + 12,
        l.title.w,
        ui.language().choose("Appels", "Calls"),
        Font::Title,
        INK,
    );
    round_button(c, l.back, Icon::Back, SECONDARY, false);
    if let Some(error) = ui.calls.failure {
        fitted(
            c,
            40,
            132,
            crate::WIDTH as i32 - 80,
            crate::connectivity::failure_label(error, ui.language()),
            Font::Small,
            RED,
        );
    }
    for index in 0..ui.public_call_count() {
        let Some(value) = ui.public_call(index) else {
            continue;
        };
        let row = l.row(index);
        Material::Inset.paint(c, row, 22, Some(b), ui.high_contrast);
        icons::draw(c, Icon::Call, row.x + 16, row.y + 16, 28, MINT);
        let title = match value.call.state {
            CallState::Incoming => ui.language().choose("Appel entrant", "Incoming call"),
            CallState::Dialling => ui.language().choose("Composition…", "Dialling…"),
            CallState::Alerting => ui.language().choose("Sonnerie…", "Ringing…"),
            CallState::Active => ui.language().choose("Appel en cours", "Active call"),
            CallState::Held => ui.language().choose("Appel en attente", "Call on hold"),
            CallState::Releasing => ui
                .language()
                .choose("Fermeture de l’appel…", "Ending call…"),
            CallState::Unknown => ui
                .language()
                .choose("Vérification de l’appel…", "Reconciling call…"),
            CallState::Ended => ui.language().choose("Appel terminé", "Call ended"),
        };
        fitted(
            c,
            row.x + 56,
            row.y + 14,
            row.w - 68,
            title,
            Font::Label,
            INK,
        );
        fitted(
            c,
            row.x + 56,
            row.y + 42,
            row.w - 68,
            if value.pending || ui.calls.pending.is_some_and(|r| r.call == value.call.id) {
                ui.language()
                    .choose("Commande en cours…", "Command pending…")
            } else if value.call.emergency {
                ui.language().choose("Appel d’urgence", "Emergency call")
            } else if ui.session_covered() {
                ui.language().choose("Appareil verrouillé", "Device locked")
            } else {
                ui.language().choose("Ligne mobile", "Mobile line")
            },
            Font::Small,
            SECONDARY,
        );
        if let Some(action) = layout::calls::primary(ui, index) {
            action_button(c, ui, l.action(index, false, ui), value.call.id, action);
        }
        action_button(
            c,
            ui,
            l.action(index, true, ui),
            value.call.id,
            CallAction::Hangup,
        );
    }
    c.set_clip(clip);
    c.opacity = opacity;
}
fn action_button(
    c: &mut Canvas<'_>,
    ui: &UiState,
    rect: Rect,
    call: gen_app_contract::telephony::CallId,
    action: CallAction,
) {
    let enabled = ui.call_action_enabled(call, action);
    let color = if !enabled {
        MUTED
    } else if action == CallAction::Hangup {
        RED
    } else {
        MINT
    };
    c.round_rect(rect, 22, color, if enabled { 32 } else { 12 });
    icons::draw(
        c,
        if action == CallAction::Hangup {
            Icon::Close
        } else if action == CallAction::Hold {
            Icon::Down
        } else {
            Icon::Call
        },
        rect.x + 12,
        rect.y + 11,
        22,
        color,
    );
    let (fr, en) = match action {
        CallAction::Answer => ("Répondre", "Answer"),
        CallAction::Hangup
            if (0..ui.public_call_count())
                .filter_map(|i| ui.public_call(i))
                .any(|v| v.call.id == call && v.call.state == CallState::Incoming) =>
        {
            ("Refuser", "Decline")
        }
        CallAction::Hangup => ("Raccrocher", "Hang up"),
        CallAction::Hold => ("En attente", "Hold"),
        CallAction::Resume => ("Reprendre", "Resume"),
    };
    fitted(
        c,
        rect.x + 42,
        rect.y + 14,
        rect.w - 52,
        ui.language().choose(fr, en),
        Font::Small,
        color,
    );
}
