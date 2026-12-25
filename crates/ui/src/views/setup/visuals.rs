//! Native orbital vocabulary. Integer geometry, bounded segments, no textures,
//! trigonometry, allocation or permanently animated wallpaper.
use super::*;
pub(super) use crate::components::orbit::{arc, point};

pub(super) enum Emblem<'a> {
    Identity(&'a str),
    Protection,
    Local,
    Working,
}
pub(super) fn emblem(
    c: &mut Canvas<'_>,
    ui: &UiState,
    b: crate::Backdrop<'_>,
    area: Rect,
    kind: Emblem<'_>,
    now: u64,
) {
    let center = (area.x + area.w / 2, area.y + area.h / 2);
    let radius = area.w / 2;
    let arrival = ui.system.feedback.arrival(now, ui.reduced_motion);
    let sweep = if matches!(kind, Emblem::Working) && !ui.reduced_motion {
        ((now / 60) % 100) as i32
    } else {
        (1024 - arrival) * 18 / 1024
    };
    let p = ui.system.feedback.response(now, ui.reduced_motion);
    let edge = if ui.high_contrast { 150 } else { 38 };
    c.halo(
        center,
        radius - 10,
        24,
        MINT,
        if ui.high_contrast {
            0
        } else {
            12 + (p * 12 / 1024) as u8
        },
    );
    arc(c, (center.0, center.1, radius), 0..100, INK, edge);
    arc(
        c,
        (center.0, center.1, radius - 5),
        sweep..sweep + 28,
        MINT,
        190,
    );
    arc(
        c,
        (center.0, center.1, radius - 5),
        sweep + 50..sweep + 78,
        INK,
        140,
    );
    let r = radius - 20;
    Material::Control.paint(
        c,
        Rect::new(center.0 - r, center.1 - r, r * 2, r * 2),
        r,
        Some(b),
        ui.high_contrast,
    );
    for tick in [8, 33, 58, 83] {
        let pos = point(center, radius, tick + sweep);
        c.circle(pos.0, pos.1, 3, MINT, 210);
    }
    match kind {
        Emblem::Identity(label) => {
            c.centered(
                Rect::new(center.0 - r, center.1 - 26, r * 2, 52),
                label,
                if label.len() > 2 {
                    Font::Title
                } else {
                    Font::Heading
                },
                INK,
            );
        }
        Emblem::Protection | Emblem::Working => {
            icons::draw(c, Icon::Shield, center.0 - 25, center.1 - 25, 50, INK);
            if matches!(kind, Emblem::Working) {
                arc(
                    c,
                    (center.0, center.1, r - 9),
                    sweep + 15..sweep + 40,
                    MINT,
                    180,
                );
            }
        }
        Emblem::Local => {
            icons::draw(c, Icon::Lock, center.0 - 18, center.1 - 18, 36, INK);
        }
    }
}

pub(super) struct OptionCard<'a> {
    pub title: &'a str,
    pub detail: &'a str,
    pub icon: Icon,
    pub selected: bool,
}
pub(super) fn option(
    c: &mut Canvas<'_>,
    ui: &UiState,
    b: crate::Backdrop<'_>,
    r: Rect,
    option: OptionCard<'_>,
) {
    Material::Card.paint(c, r, 26, Some(b), ui.high_contrast);
    let icon = Rect::new(r.x + 16, r.y + 20, 60, 60);
    Material::Control.paint(c, icon, 30, Some(b), ui.high_contrast);
    icons::draw(
        c,
        option.icon,
        icon.x + 17,
        icon.y + 17,
        26,
        if option.selected { MINT } else { SECONDARY },
    );
    fitted(
        c,
        r.x + 94,
        r.y + 26,
        r.w - 145,
        option.title,
        Font::Body,
        INK,
    );
    fitted(
        c,
        r.x + 94,
        r.y + 54,
        r.w - 116,
        option.detail,
        Font::Caption,
        SECONDARY,
    );
    if option.selected {
        c.circle(r.x + r.w - 28, r.y + 34, 10, MINT, 24);
        icons::draw(c, Icon::Check, r.x + r.w - 36, r.y + 26, 16, MINT);
        arc(c, (icon.x + 30, icon.y + 30, 29), 0..28, MINT, 210);
    }
    if ui.system.pressed(r) {
        c.round_rect(r, 26, INK, 18);
    }
}

pub(super) fn journey(c: &mut Canvas<'_>, ui: &UiState) {
    let s = &ui.system;
    if s.purpose != Purpose::Install {
        return;
    }
    let step = match s.stage {
        Stage::Welcome => 0,
        Stage::Language => 1,
        Stage::Keyboard => 2,
        Stage::TimeZone => 3,
        Stage::Method | Stage::Credential | Stage::Confirm | Stage::Creating => 4,
        Stage::Recovery | Stage::RecoveryConfirm => 5,
        _ => 6,
    };
    let label = if step < 4 {
        ui.language().choose("PERSONNALISER", "PERSONALIZE")
    } else if step < 6 {
        ui.language().choose("PROTÉGER", "PROTECT")
    } else {
        ui.language().choose("VOTRE ESPACE", "YOUR SPACE")
    };
    c.centered(Rect::new(116, 69, 248, 25), label, Font::Small, SECONDARY);
    for i in 0..7 {
        c.round_rect(
            Rect::new(148 + i * 27, 106, if i == step { 23 } else { 16 }, 3),
            1,
            if i <= step { MINT } else { MUTED },
            if i <= step { 220 } else { 65 },
        );
    }
}
