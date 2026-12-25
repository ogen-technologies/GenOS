//! System lifecycle surfaces, with shared material and geometry on CPU/GPU.
use super::*;
use crate::layout::desktop::form;
use crate::{PowerStage, layout::power as g};
use gen_system::power::{Action as PowerAction, Failure};
fn moved(r: Rect, dy: i32) -> Rect {
    Rect::new(r.x, r.y + dy, r.w, r.h)
}
pub(super) fn menu(c: &mut Canvas<'_>, ui: &UiState, now: u64, b: crate::Backdrop<'_>) {
    let p = ui.power_progress(now);
    let dy = g::offset(p);
    c.round_rect(layout::CANVAS, 0, 0, (p * 166 / 1024) as u8);
    header::status(c, ui, now);
    let tr = |fr, en| ui.language().choose(fr, en);
    c.centered(
        g::body(Rect::new(24, 150 + dy, 432, 44)),
        tr("Appareil", "Device"),
        Font::Title,
        INK,
    );
    Material::Card.paint(
        c,
        g::body(Rect::new(24, 226 + dy, 432, 300)),
        32,
        Some(b),
        ui.high_contrast,
    );
    match ui.power_stage() {
        Some(PowerStage::Menu) => {
            for (r, icon, label, enabled) in [
                (
                    g::SHUTDOWN,
                    Icon::Power,
                    tr("Éteindre", "Power off"),
                    ui.power_capabilities().shutdown,
                ),
                (
                    g::RESTART,
                    Icon::Refresh,
                    tr("Redémarrer", "Restart"),
                    ui.power_capabilities().restart,
                ),
            ] {
                let r = moved(r, dy);
                round_button(c, r, icon, if enabled { INK } else { MUTED }, false);
                c.centered(
                    Rect::new(r.x - 32, r.y + r.h + 14, r.w + 64, 24),
                    label,
                    Font::Label,
                    if enabled { INK } else { MUTED },
                );
            }
            round_button(c, moved(g::SLEEP, dy), Icon::Lock, MINT, false);
            c.centered(
                g::body(Rect::new(32, 484 + dy, 416, 24)),
                tr("Mettre en veille", "Sleep"),
                Font::Caption,
                SECONDARY,
            );
        }
        Some(PowerStage::Confirm(which)) => {
            let (icon, name) = match which {
                PowerAction::Shutdown => (
                    Icon::Power,
                    tr("Éteindre l’appareil ?", "Power off device?"),
                ),
                PowerAction::Restart => (
                    Icon::Refresh,
                    tr("Redémarrer l’appareil ?", "Restart device?"),
                ),
            };
            centered_fitted(
                c,
                g::body(Rect::new(40, 270 + dy, 400, 38)),
                name,
                Font::Title,
                INK,
            );
            c.centered(
                g::body(Rect::new(40, 326 + dy, 400, 24)),
                tr("Votre coffre sera fermé.", "Your vault will be locked."),
                Font::Caption,
                SECONDARY,
            );
            round_button(c, moved(g::CONFIRM, dy), icon, MINT, true);
        }
        Some(PowerStage::Preparing(which)) => {
            icons::draw(
                c,
                Icon::Lock,
                220 + layout::desktop::FORM_OFFSET_X,
                280 + dy + g::BODY_OFFSET_Y,
                40,
                MINT,
            );
            c.centered(
                g::body(Rect::new(40, 350 + dy, 400, 40)),
                match which {
                    PowerAction::Shutdown => tr("Extinction…", "Powering off…"),
                    PowerAction::Restart => tr("Redémarrage…", "Restarting…"),
                },
                Font::Title,
                INK,
            );
            c.centered(
                g::body(Rect::new(40, 416 + dy, 400, 24)),
                tr(
                    "Sauvegarde et fermeture du coffre",
                    "Saving and locking the vault",
                ),
                Font::Caption,
                SECONDARY,
            );
        }
        Some(PowerStage::Failed(why)) => {
            icons::draw(
                c,
                Icon::Shield,
                220 + layout::desktop::FORM_OFFSET_X,
                278 + dy + g::BODY_OFFSET_Y,
                40,
                AMBER,
            );
            c.centered(
                g::body(Rect::new(40, 340 + dy, 400, 32)),
                tr("Session protégée", "Session protected"),
                Font::Title,
                INK,
            );
            let text = match why {
                Failure::Unavailable => tr(
                    "Action indisponible sur cet appareil.",
                    "Action unavailable on this device.",
                ),
                Failure::Storage => tr(
                    "La sauvegarde n’a pas pu être terminée.",
                    "Saving could not be completed.",
                ),
                Failure::ExternalPower => tr(
                    "Débranchez l’USB pour éteindre cet appareil.",
                    "Unplug USB to power off this device.",
                ),
                Failure::Firmware => tr(
                    "Le matériel n’a pas confirmé l’action.",
                    "The hardware did not confirm the action.",
                ),
            };
            centered_fitted(
                c,
                g::body(Rect::new(44, 400 + dy, 392, 48)),
                text,
                Font::Caption,
                SECONDARY,
            );
        }
        None => return,
    }
    if !matches!(ui.power_stage(), Some(PowerStage::Preparing(_))) {
        let r = moved(g::CANCEL, dy);
        round_button(c, r, Icon::Close, SECONDARY, false);
        c.centered(
            form(Rect::new(24, r.y + r.h + 10, 432, 24)),
            tr("Fermer", "Close"),
            Font::Caption,
            SECONDARY,
        );
    }
}
