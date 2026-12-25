//! Trusted setup presentation. Shared geometry and bounded route motion are used
//! by both renderers. Outgoing pages never retain or display private field data.
use super::*;
use crate::layout::setup as g;
use crate::navigation::Layer;
mod pages;
mod pattern;
mod visuals;
use crate::state::setup::{AccountPage, Message, Page, Purpose};
use gen_system::{
    credential::Method,
    locale::{KeyboardLayout, Language},
    setup::{BootPhase, Stage},
};

pub(super) fn credential(
    c: &mut Canvas<'_>,
    ui: &UiState,
    now: u64,
    b: crate::Backdrop<'_>,
    method: Method,
    live: bool,
) {
    pages::credential(c, ui, now, b, method, live, false);
}

fn choice(
    c: &mut Canvas<'_>,
    ui: &UiState,
    b: crate::Backdrop<'_>,
    r: Rect,
    label: &str,
    selected: bool,
    icon: Icon,
) {
    Material::Card.paint(c, r, 20, Some(b), ui.high_contrast);
    if ui.system.pressed(r) {
        c.round_rect(r, 20, INK, 16);
    }
    round_button(
        c,
        Rect::new(r.x + 10, r.y + 8, 48, 48),
        icon,
        if selected { MINT } else { SECONDARY },
        selected,
    );
    fitted(c, r.x + 74, r.y + 22, r.w - 122, label, Font::Body, INK);
    if selected {
        icons::draw(c, Icon::Check, r.x + r.w - 32, r.y + 24, 18, MINT);
    }
}
fn dots(c: &mut Canvas<'_>, count: usize, y: i32) {
    let n = count.min(20) as i32;
    for i in 0..n {
        c.circle(240 - (n - 1) * 7 + i * 14, y, 4, INK, 245);
    }
}
fn text_field<const N: usize>(
    c: &mut Canvas<'_>,
    ui: &UiState,
    rect: Rect,
    text: &gen_desktop::text::TextBuffer<N>,
    placeholder: &str,
    now: u64,
    live: bool,
) {
    let clip = c.clip();
    c.clip_content(Rect::new(rect.x + 18, rect.y + 6, rect.w - 36, rect.h - 12));
    let (start, end) = layout::text_window(text, rect.w - 40);
    let empty = !live || text.as_str().is_empty();
    let y = rect.y + (rect.h - Font::Body.height()) / 2;
    c.text(
        rect.x + 20,
        y,
        if empty {
            placeholder
        } else {
            &text.as_str()[start..end]
        },
        Font::Body,
        if empty { SECONDARY } else { INK },
    );
    if live && ui.keyboard.visible() && ui.keyboard.caret_visible(now) {
        let x = rect.x
            + 20
            + crate::typography::width(&text.as_str()[start..text.cursor()], Font::Body);
        c.round_rect(Rect::new(x, y, 2, Font::Body.height()), 1, MINT, 255);
    }
    c.set_clip(clip);
}

fn local_time(ui: &UiState, page: Page) -> Text {
    use core::fmt::Write;
    let mut text = city(page.settings.timezone.name());
    if let Some(date) = ui
        .status()
        .utc_seconds
        .and_then(|t| page.settings.timezone.local_seconds(t))
        .and_then(gen_hal::status::utc_date)
    {
        let hour = if page.settings.hour_24 {
            date.hour
        } else {
            let h = date.hour % 12;
            if h == 0 { 12 } else { h }
        };
        let _ = write!(text, " · {hour:02}:{:02}", date.minute);
        if !page.settings.hour_24 {
            let _ = write!(text, " {}", if date.hour < 12 { "AM" } else { "PM" });
        }
    }
    text
}
fn city(name: &str) -> Text {
    use core::fmt::Write;
    let mut out = Text::default();
    for ch in name.rsplit('/').next().unwrap_or(name).chars() {
        let _ = out.write_char(if ch == '_' { ' ' } else { ch });
    }
    out
}
pub(super) fn draw(c: &mut Canvas<'_>, ui: &UiState, now: u64, b: crate::Backdrop<'_>) {
    let s = &ui.system;
    let language = ui.language();
    let tr = |fr, en| language.choose(fr, en);
    c.round_rect(layout::CANVAS, 0, DEEP, 150);
    crate::brand::header_logo(c);
    if matches!(
        s.phase,
        BootPhase::Loading
            | BootPhase::StorageError
            | BootPhase::IncompatibleStorage
            | BootPhase::EntropyError
    ) {
        c.offset_x = layout::desktop::FORM_OFFSET_X;
        c.centered(Rect::new(32, 146, 416, 80), "OGEN", Font::Hero, INK);
        visuals::emblem(
            c,
            ui,
            b,
            Rect::new(130, 250, 220, 220),
            if s.phase == BootPhase::Loading {
                visuals::Emblem::Working
            } else {
                visuals::Emblem::Protection
            },
            now,
        );
        c.centered(
            Rect::new(24, 504, 432, 40),
            match s.phase {
                BootPhase::IncompatibleStorage => {
                    tr("Installation incompatible", "Incompatible installation")
                }
                BootPhase::StorageError => tr("Stockage indisponible", "Storage unavailable"),
                BootPhase::EntropyError => tr("Protection indisponible", "Protection unavailable"),
                _ => tr("Démarrage", "Starting up"),
            },
            Font::Body,
            SECONDARY,
        );
        if s.phase != BootPhase::Loading {
            c.centered(
                Rect::new(24, 556, 432, 40),
                tr("Vos données sont conservées.", "Your data is preserved."),
                Font::Caption,
                SECONDARY,
            );
        }
        c.offset_x = 0;
        return;
    }
    let footer = g::next_at(ui.keyboard.progress(now));
    let body_bottom = if layout::desktop::ENABLED
        && s.method == Method::Pattern
        && matches!(
            s.stage,
            Stage::Credential | Stage::Confirm | Stage::Authenticate
        ) {
        crate::HEIGHT as i32 - 24
    } else {
        footer.y - 12
    };
    let body = Rect::new(0, 122, 480, (body_bottom - 122).max(250));
    if let Some(m) = s.motion.filter(|m| m.active(now) && !ui.reduced_motion) {
        let style = m.style(now).with_handedness(ui.handedness());
        for (page, layer) in [(m.from, style.from), (m.to, style.to)] {
            draw_layer(c, ui, now, b, page, layer, body);
        }
    } else {
        draw_layer(
            c,
            ui,
            now,
            b,
            s.page(),
            Layer {
                x: 0,
                clip: body,
                alpha: 255,
            },
            body,
        );
    }
    c.offset_x = 0;
    c.offset_y = 0;
    c.opacity = 255;
    c.reset_clip();
    if s.can_back() {
        back_button(c, g::back(ui.handedness()), s.pressed(g::BACK));
    }
    c.offset_x = layout::desktop::FORM_OFFSET_X;
    visuals::journey(c, ui);
    if s.message != Message::None {
        c.opacity = s.error_alpha(now, ui.reduced_motion);
        let message = match s.message {
            Message::Length if s.method == Method::Pattern => tr(
                "Reliez au moins 6 points distincts.",
                "Connect at least 6 different dots.",
            ),
            Message::Length => tr(
                "Vérifiez la longueur du secret.",
                "Check the length of your secret.",
            ),
            Message::Mismatch => tr(
                "Les valeurs ne correspondent pas.",
                "The values do not match.",
            ),
            Message::Unavailable => tr(
                "Connexion Cloud indisponible.",
                "Cloud connection is unavailable.",
            ),
            Message::InvalidAddress => tr("Identifiant invalide.", "Invalid username."),
            Message::DeviceRequired => tr(
                "Identité matérielle requise.",
                "Hardware identity required.",
            ),
            Message::RegistrationUsed => tr(
                "Un compte a déjà été créé sur ce téléphone.",
                "An account was already created on this phone.",
            ),
            Message::CodeExpired => tr(
                "Code expiré. Demandez-en un nouveau.",
                "Code expired. Request a new one.",
            ),
            _ => tr(
                "Opération refusée. Réessayez.",
                "Unable to complete. Please retry.",
            ),
        };
        c.centered(
            if ui.keyboard.visible() {
                Rect::new(24, g::next_at(ui.keyboard.progress(now)).y - 30, 324, 30)
            } else if matches!(
                s.stage,
                Stage::Credential | Stage::Confirm | Stage::Authenticate
            ) {
                Rect::new(24, 288 + g::body_offset(ui.keyboard.progress(now)), 432, 26)
            } else {
                Rect::new(24, g::next_at(ui.keyboard.progress(now)).y - 34, 432, 28)
            },
            message,
            Font::Small,
            AMBER,
        );
    }

    c.opacity = 255;
    let gesture_commit = s.method == Method::Pattern
        && matches!(
            s.stage,
            Stage::Credential | Stage::Confirm | Stage::Authenticate
        );
    if !s.busy() && !gesture_commit && !ui.terminal_review_expired() {
        let enabled = s.primary_enabled();
        fitted(
            c,
            40,
            footer.y + 21,
            320,
            s.primary_label(),
            Font::Body,
            if enabled { INK } else { MUTED },
        );
        round_button(
            c,
            footer,
            if s.stage == Stage::EndSession {
                Icon::Check
            } else {
                Icon::Arrow
            },
            if enabled { MINT } else { MUTED },
            enabled,
        );
    }
    // Draw while closing too, using the same interpolated inset as hit testing.
    c.offset_x = 0;
    if ui.keyboard.progress(now) > 0 {
        super::keyboard::keyboard(c, ui, now, b);
    }
}
fn draw_layer(
    c: &mut Canvas<'_>,
    ui: &UiState,
    now: u64,
    b: crate::Backdrop<'_>,
    page: Page,
    layer: Layer,
    viewport: Rect,
) {
    c.set_clip(layout::desktop::form(layer.clip.intersection(viewport)));
    c.offset_x = layer.x + layout::desktop::FORM_OFFSET_X;
    c.offset_y = g::body_offset(ui.keyboard.progress(now));
    c.opacity = layer.alpha;
    let live = page.same_route(ui.system.page());
    pages::draw(c, ui, now, b, page, live);
}
