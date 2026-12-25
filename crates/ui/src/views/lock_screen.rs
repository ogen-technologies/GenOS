//! System-only cover: no application previews, shortcuts or private publications.
use super::*;
use crate::{DeviceScreen, state::setup::Purpose};
use gen_system::{credential::Method, setup::Stage};
mod authentication;

pub(crate) fn lock_screen(c: &mut Canvas<'_>, ui: &UiState, now: u64, b: crate::Backdrop<'_>) {
    if ui.power_visible() {
        super::power::menu(c, ui, now, b);
        return;
    }
    if ui.public_calls_expanded() {
        header::status_locked(c, ui);
        super::calls::draw(c, ui, now, b);
        return;
    }
    let unlock_tool = ui.system.purpose == Purpose::Unlock
        && ui.system.stage == Stage::Credential
        && ui.device_screen() == DeviceScreen::Challenge;
    if ui.system.covered() && !unlock_tool {
        super::setup::draw(c, ui, now, b);
        round_button(
            c,
            layout::power::cover_trigger(ui.desktop.handedness()),
            Icon::Power,
            SECONDARY,
            false,
        );
        return;
    }
    content(c, ui, now, b);
    super::calls::draw(c, ui, now, b);
}

/// Recompose the public cover after trusted success. Existing public wallpaper
/// is sampled directly; there is no outgoing credential bitmap or new surface.
pub(crate) fn lock_handoff(
    c: &mut Canvas<'_>,
    ui: &UiState,
    now: u64,
    wallpaper: crate::Backdrop<'_>,
    frost: crate::Backdrop<'_>,
) {
    if ui.public_calls_visible() {
        return;
    }
    let alpha = ui.lock_handoff_alpha(now);
    if alpha == 0 {
        return;
    }
    let opacity = c.opacity;
    c.opacity = (u16::from(opacity) * u16::from(alpha) / 255) as u8;
    c.surface(layout::CANVAS, wallpaper, layout::CANVAS, 0);
    content(c, ui, now, frost);
    c.opacity = opacity;
}

fn content(c: &mut Canvas<'_>, ui: &UiState, now: u64, b: crate::Backdrop<'_>) {
    let l = ui.lock_layout(now);
    let p = l.progress;
    let opacity = c.opacity;
    let live = ui.device_screen() == DeviceScreen::Challenge;
    let pending = ui.device_screen() == DeviceScreen::Opening;
    let method = ui.lock_method();
    let feedback = (method == Method::Pattern)
        .then(|| ui.authentication_feedback(now))
        .flatten();
    let collapse = feedback.map_or(0, |p| p.collapse);
    c.round_rect(layout::CANVAS, 0, DEEP, 72);
    header::status_locked(c, ui);
    round_button(
        c,
        layout::power::cover_trigger(ui.desktop.handedness()),
        Icon::Power,
        SECONDARY,
        false,
    );
    header::clock_at(c, ui, l.clock, l.clock_scale);
    super::notifications::summaries(c, ui, now, b, true);
    c.centered(
        l.subtitle,
        if feedback.is_some_and(|p| p.status == crate::AuthenticationStatus::Accepted) {
            ui.language().choose("Accès confirmé", "Access confirmed")
        } else if ui.secure_storage {
            ui.tr("Appareil verrouillé")
        } else {
            ui.tr("Session temporaire")
        },
        Font::Caption,
        SECONDARY,
    );

    // The original control becomes the real field/grid. All contents are
    // clipped before painting and use the same public projection as input.
    let surface = if feedback.is_some() {
        l.authentication_surface(collapse)
    } else {
        l.surface
    };
    let radius = crate::launcher_space::mix(l.radius, 56, collapse);
    Material::Control.paint(c, surface, radius, Some(b), ui.high_contrast);
    c.opacity = (u32::from(opacity) * (1024 - p) as u32 / 1024) as u8;
    icons::draw(
        c,
        Icon::Lock,
        l.surface.x + (l.surface.w - 32) / 2,
        l.surface.y + (l.surface.h - 32) / 2,
        32,
        INK,
    );
    c.opacity = (u32::from(c.opacity) * (1024 - collapse) as u32 / 1024) as u8;
    c.centered(
        l.caption,
        if ui.secure_storage {
            ui.tr("Déverrouiller")
        } else {
            ui.tr("Ouvrir la session")
        },
        Font::Label,
        INK,
    );
    c.round_rect(
        layout::desktop::form(Rect::new(174, crate::HEIGHT as i32 - 9, 132, 4)),
        2,
        INK,
        170,
    );

    c.opacity = (u32::from(opacity) * p as u32 / 1024) as u8;
    if p > 0 && ui.secure_storage {
        if method == Method::Passphrase {
            let count = if live {
                ui.secret.as_str().chars().count().min(20) as i32
            } else {
                0
            };
            if count == 0 {
                c.centered(l.surface, ui.tr("Phrase secrète"), Font::Body, SECONDARY);
            }
            for i in 0..count {
                c.circle(
                    l.surface.x + l.surface.w / 2 - (count - 1) * 6 + i * 12,
                    l.surface.y + l.surface.h / 2,
                    3,
                    INK,
                    255,
                );
            }
        } else if let Some(feedback) = feedback {
            authentication::draw(c, ui, l, feedback);
        } else {
            let clip = c.clip();
            c.set_clip(clip.intersection(l.tool_clip));
            let offsets = (c.offset_x, c.offset_y);
            c.offset_x = l.tool_offset_x;
            c.offset_y = l.tool_offset_y;
            super::setup::credential(c, ui, now, b, method, live);
            (c.offset_x, c.offset_y) = offsets;
            c.set_clip(clip);
        }
        back_button(c, l.back, false);
        if method != Method::Pattern {
            let enabled = live && (method == Method::Passphrase || ui.system.primary_enabled());
            round_button(
                c,
                l.submit,
                Icon::Arrow,
                if enabled { MINT } else { MUTED },
                enabled,
            );
        }
    }
    c.opacity = opacity;
    if ui.secure_storage && !pending && !ui.lock_handoff_active(now) {
        c.opacity = (u32::from(opacity) * (1024 - collapse) as u32 / 1024) as u8;
        c.centered(
            l.recover,
            ui.language()
                .choose("Récupérer mon accès", "Recover my access"),
            Font::Caption,
            SECONDARY,
        );
        c.opacity = opacity;
    }
    if pending {
        c.centered(
            layout::desktop::form(Rect::new(24, 188, 432, 30)),
            if feedback.is_some() {
                ui.language()
                    .choose("Vérification du schéma…", "Checking pattern…")
            } else {
                ui.tr("Ouverture de la session…")
            },
            Font::Body,
            SECONDARY,
        );
    }
    let retry = ui.authentication_retry_seconds(now);
    if retry > 0 {
        let text = format_retry(ui, retry);
        c.centered(
            layout::desktop::form(Rect::new(24, 188, 432, 30)),
            text.as_str(),
            Font::Body,
            SECONDARY,
        );
    }
    if live && retry == 0 && ui.system.message != crate::state::setup::Message::None {
        c.opacity = (u16::from(opacity) * u16::from(ui.system.error_alpha(now, ui.reduced_motion))
            / 255) as u8;
        c.centered(
            layout::desktop::form(Rect::new(24, 188, 432, 30)),
            if method == Method::Pattern
                && ui.system.message == crate::state::setup::Message::Length
            {
                ui.language()
                    .choose("Schéma trop court", "Pattern too short")
            } else {
                ui.language()
                    .choose("Vérifiez votre saisie.", "Check your input.")
            },
            Font::Body,
            AMBER,
        );
        c.opacity = opacity;
    }
    if let Some(r) = layout::notice(ui, now) {
        Material::Notice.paint(c, r, 14, Some(b), ui.high_contrast);
        centered_fitted(c, r.inset(5), ui.toast, Font::Small, INK);
    }
    if !ui.lock_handoff_active(now) && ui.keyboard.progress(now) > 0 {
        super::keyboard::keyboard(c, ui, now, b);
    }
    c.opacity = opacity;
}
fn format_retry(ui: &UiState, retry: u64) -> Text {
    use core::fmt::Write;
    let mut text = Text::default();
    let _ = write!(
        text,
        "{} {retry} s",
        ui.language().choose("Réessayez dans", "Try again in")
    );
    text
}
