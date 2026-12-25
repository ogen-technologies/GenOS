//! Secret content is rendered only as fixed mask dots. The painter never borrows
//! an input buffer; CPU/GPU command arenas contain public metadata and geometry.
use super::*;
use crate::state::project_credentials::{Control, Page};
use gen_app_contract::project_credentials::Kind;
pub(super) fn draw(c: &mut Canvas<'_>, ui: &UiState, b: crate::Backdrop<'_>, _now: u64) {
    let Some(request) = ui.project_credentials() else {
        return;
    };
    let g = layout::project_credentials::layout(ui.handedness(), ui.keyboard.visible());
    let original = c.opacity;
    c.opacity = (u16::from(original)
        * u16::from(ui.project_credentials.alpha(
            _now,
            ui.reduced_motion || ui.graphics_mode().minimal_motion(),
        ))
        / 255) as u8;
    c.round_rect(layout::CANVAS, 0, DEEP, 232);
    Material::Overlay.paint(c, g.panel, 20, Some(b), ui.high_contrast);
    fitted(
        c,
        g.title.x,
        g.title.y + 10,
        g.title.w,
        ui.language()
            .choose("Accès à la connexion", "Connection access"),
        Font::Title,
        INK,
    );
    back_button(c, g.back, false);
    fitted(
        c,
        g.source.x,
        g.source.y,
        g.source.w,
        ui.app_label(request.scope.application),
        Font::Label,
        SECONDARY,
    );
    let lines = flow_text_height(request.host.as_str(), g.destination.w, Font::Body);
    flow_text(
        c,
        Rect::new(
            g.destination.x,
            g.destination.y,
            g.destination.w,
            if ui.project_credentials.page == Page::Destination {
                lines
            } else {
                lines.min(48)
            },
        ),
        request.host.as_str(),
        Font::Body,
        INK,
    );
    label(
        c,
        g.destination.x,
        g.destination.y
            + if ui.project_credentials.page == Page::Destination {
                lines + 18
            } else {
                g.destination.h - 18
            },
        format_args!("{} · TLS · {}", request.transport.label(), request.port),
        Font::Caption,
        MINT,
    );
    match ui.project_credentials.page {
        Page::Destination => {
            flow_text(
                c,
                Rect::new(
                    g.destination.x,
                    g.destination.y + lines + 62,
                    g.destination.w,
                    96,
                ),
                ui.language().choose(
                    "Vérifiez cette destination avant d’y associer un accès privé.",
                    "Verify this destination before associating private credentials.",
                ),
                Font::Body,
                SECONDARY,
            );
        }
        Page::Input => {
            let (user, secret) = ui.project_credentials.counts();
            if request.kind == Kind::Basic {
                field(
                    c,
                    ui,
                    b,
                    g.username,
                    Control::Username,
                    ui.language().choose("Identifiant", "Username"),
                    user,
                );
            }
            field(
                c,
                ui,
                b,
                if request.kind == Kind::Basic {
                    g.secret
                } else {
                    g.username
                },
                Control::Secret,
                if request.kind == Kind::Basic {
                    ui.language().choose("Mot de passe", "Password")
                } else {
                    ui.language().choose("Jeton d’accès", "Access token")
                },
                secret,
            );
            if g.notice.h > 20 {
                let error = ui.project_credential_input_error();
                let message = match error {
                    Some(true) => ui.language().choose(
                        "Limite atteinte. Effacez le champ avant de saisir de nouveau.",
                        "Limit reached. Clear the field before entering again.",
                    ),
                    Some(false) => ui.language().choose(
                        "Vérifiez le format de l’identifiant ou du secret saisi.",
                        "Check the format of the username or secret.",
                    ),
                    None => ui.language().choose(
                        "Saisie système protégée. Accès privé dans le coffre de ce profil.",
                        "Protected system input. Private access in this profile’s vault.",
                    ),
                };
                flow_text(
                    c,
                    g.notice,
                    message,
                    Font::Small,
                    if error.is_some() { AMBER } else { SECONDARY },
                );
            }
            if request.stored_revision != 0 && !ui.keyboard.visible() {
                centered_fitted(
                    c,
                    g.delete,
                    ui.language()
                        .choose("Supprimer l’accès enregistré", "Delete saved access"),
                    Font::Small,
                    RED,
                );
            }
        }
        Page::Replace | Page::Delete => {
            let removing = ui.project_credentials.page == Page::Delete;
            flow_text(
                c,
                Rect::new(g.username.x, g.username.y, g.username.w, 140),
                if removing {
                    ui.language().choose("Supprimer cet accès ? La connexion ne pourra plus utiliser ces identifiants. Les droits Internet restent inchangés.","Delete this access? This connection will no longer use these credentials. Internet permissions remain unchanged.")
                } else {
                    ui.language().choose("Remplacer l’accès enregistré ? Les prochains échanges de cette connexion utiliseront votre nouvelle saisie.","Replace saved access? Future exchanges on this connection will use your new credentials.")
                },
                Font::Body,
                INK,
            );
        }
    }
    if ui.project_credentials.failed {
        fitted(
            c,
            g.delete.x,
            g.delete.y - 22,
            g.delete.w,
            ui.language().choose(
                "Non enregistré. Vérifiez puis saisissez à nouveau.",
                "Not saved. Check and enter again.",
            ),
            Font::Small,
            AMBER,
        );
    }
    Material::Control.paint(c, g.save, 12, Some(b), ui.high_contrast);
    let enabled = if ui.project_credentials.page == Page::Input {
        ui.project_credential_can_submit()
    } else {
        !ui.project_credentials.pending
    };
    centered_fitted(
        c,
        g.save,
        if ui.project_credentials.pending {
            ui.language().choose("Validation…", "Validating…")
        } else {
            match ui.project_credentials.page {
                Page::Destination => ui.language().choose("Continuer", "Continue"),
                Page::Input => ui
                    .language()
                    .choose("Enregistrer dans le coffre", "Save in vault"),
                Page::Replace => ui.language().choose("Remplacer l’accès", "Replace access"),
                Page::Delete => ui.language().choose("Supprimer l’accès", "Delete access"),
            }
        },
        Font::Label,
        if enabled { MINT } else { MUTED },
    );
    if ui.project_credentials.page == Page::Input {
        super::keyboard::keyboard(c, ui, _now, b);
    }
    c.opacity = original;
}
fn field(
    c: &mut Canvas<'_>,
    ui: &UiState,
    b: crate::Backdrop<'_>,
    r: Rect,
    which: Control,
    title: &str,
    count: usize,
) {
    Material::Control.paint(c, r, 12, Some(b), ui.high_contrast);
    let selected = ui.project_credentials.field == which;
    let error = ui.project_credential_field_error(which);
    let title = match error {
        Some(true) => ui.language().choose(
            "Limite atteinte : effacez ce champ",
            "Limit reached: clear this field",
        ),
        Some(false) => ui
            .language()
            .choose("Format à vérifier", "Check this field’s format"),
        None => title,
    };
    fitted(
        c,
        r.x + 14,
        r.y + 9,
        r.w - 28,
        title,
        Font::Caption,
        if error.is_some() {
            AMBER
        } else if selected {
            MINT
        } else {
            SECONDARY
        },
    );
    if count == 0 {
        c.text(
            r.x + 14,
            r.y + 29,
            ui.language().choose("Saisir ici", "Enter here"),
            Font::Small,
            MUTED,
        );
    } else {
        for i in 0..count.min(((r.w - 40) / 12).max(0) as usize) {
            c.circle(r.x + 18 + i as i32 * 12, r.y + 36, 3, INK, 255);
        }
    }
}
