use super::*;
use core::fmt::Write;

pub(super) fn draw(c: &mut Canvas<'_>, ui: &UiState, b: crate::Backdrop<'_>, offset: i32) {
    use gen_app_contract::notifications::Origin;
    Material::Card.paint(c, layout::PANEL, 28, Some(b), ui.high_contrast);
    let title = layout::navigation::title(Rect::new(28, 184, 424, 48), ui.handedness());
    fitted(
        c,
        title.x,
        title.y + 12,
        title.w,
        if ui.notification_preferences_visible() {
            "Préférences de notification"
        } else {
            "Notifications"
        },
        Font::Title,
        INK,
    );
    round_button(c, ui.notifications_back(), Icon::Back, SECONDARY, false);
    if ui.notification_error() {
        fitted(
            c,
            28,
            234,
            424,
            "Modification non enregistrée. Réessayez.",
            Font::Small,
            SECONDARY,
        );
    } else if ui.notification_pending() {
        fitted(c, 28, 234, 424, "Enregistrement…", Font::Small, SECONDARY);
    }
    if ui.notification_preferences_visible() {
        let focus = ui.notification_preferences().is_some_and(|p| p.focus);
        let r = ui.notification_focus_rect();
        Material::Inset.paint(c, r, 16, Some(b), ui.high_contrast);
        fitted(
            c,
            r.x + 14,
            r.y + 13,
            r.w - 100,
            "Concentration",
            Font::Label,
            INK,
        );
        fitted(
            c,
            r.x + r.w - 84,
            r.y + 15,
            72,
            if focus { "Activée" } else { "Désactivée" },
            Font::Small,
            if focus { MINT } else { SECONDARY },
        );
        let push = ui.notification_preferences().is_some_and(|p| p.push);
        let r = ui.notification_push_rect();
        Material::Inset.paint(c, r, 16, Some(b), ui.high_contrast);
        fitted(
            c,
            r.x + 14,
            r.y + 13,
            r.w - 100,
            "Notifications Cloud",
            Font::Label,
            INK,
        );
        fitted(
            c,
            r.x + r.w - 84,
            r.y + 15,
            72,
            if push { "Activées" } else { "Désactivées" },
            Font::Small,
            if push { MINT } else { SECONDARY },
        );
    } else {
        for (i, (label, origin)) in [
            ("Tout", None),
            ("Système", Some(Origin::System)),
            ("Apps", Some(Origin::Application)),
        ]
        .into_iter()
        .enumerate()
        {
            let r = Rect::new(28 + i as i32 * 112, 252, 104, 44);
            Material::Inset.paint(c, r, 16, Some(b), ui.high_contrast);
            centered_fitted(
                c,
                r,
                label,
                Font::Small,
                if ui.notification_filter() == origin {
                    MINT
                } else {
                    SECONDARY
                },
            );
        }
        let r = ui.notification_preferences_rect();
        Material::Inset.paint(c, r, 16, Some(b), ui.high_contrast);
        icons::draw(c, Icon::Settings, r.x + 28, r.y + 10, 24, MINT);
    }
    let list = ui.notification_list_layout();
    let saved = c.clip();
    c.clip_content(list.viewport);
    let count = ui.notification_list_count();
    if count == 0 {
        centered_fitted(
            c,
            Rect::new(list.viewport.x, list.viewport.y + 32, list.viewport.w, 44),
            if ui.notification_pending() {
                "Chargement…"
            } else if ui.notification_error() {
                "Actualisation indisponible"
            } else if ui.notification_preferences_visible() {
                "Les apps inscriront ici leurs canaux"
            } else {
                "Aucune notification"
            },
            Font::Body,
            SECONDARY,
        );
    }
    for index in list.visible(count, offset) {
        let r = list.row(index, offset);
        let r = Rect::new(r.x, r.y, r.w, r.h - 8);
        Material::Inset.paint(c, r, 18, Some(b), ui.high_contrast);
        if ui.notification_preferences_visible() {
            let (label, source, policy) = if index == 0 {
                let Some(p) = ui.notification_preferences() else {
                    continue;
                };
                ("Notifications système", "Services OGEN", p.system_policy)
            } else {
                let Some(channel) = ui.notification_list_channel(index) else {
                    continue;
                };
                (
                    channel.label.as_str(),
                    ui.app_label(channel.key.application),
                    channel.policy,
                )
            };
            fitted(c, r.x + 12, r.y + 10, r.w - 24, label, Font::Label, INK);
            fitted(
                c,
                r.x + 12,
                r.y + 38,
                r.w - 24,
                source,
                Font::Small,
                SECONDARY,
            );
            for (option, (label, enabled)) in [
                ("Autoriser", policy.enabled),
                ("Bannière", policy.banner),
                ("Son", policy.sound),
                ("Vibreur", policy.vibration),
                ("Verrou", policy.on_lock),
            ]
            .into_iter()
            .enumerate()
            {
                let button = ui.notification_policy_button(index, option);
                c.round_rect(
                    button,
                    12,
                    if enabled { MINT } else { SECONDARY },
                    if enabled { 38 } else { 12 },
                );
                centered_fitted(
                    c,
                    button,
                    label,
                    Font::Small,
                    if enabled { MINT } else { SECONDARY },
                );
            }
        } else {
            let Some(entry) = ui.notification_list_entry(index) else {
                continue;
            };
            let system = entry.origin() == Origin::System;
            fitted(
                c,
                r.x + 12,
                r.y + 8,
                r.w - 68,
                if system {
                    "SYSTÈME"
                } else {
                    ui.app_label(entry.source)
                },
                Font::Small,
                MINT,
            );
            fitted(
                c,
                r.x + 12,
                r.y + 30,
                r.w - 68,
                entry.title.as_str(),
                Font::Label,
                INK,
            );
            fitted(
                c,
                r.x + 12,
                r.y + 62,
                r.w - 28,
                entry.body.as_str(),
                Font::Small,
                SECONDARY,
            );
            if !entry.pinned {
                icons::draw(c, Icon::Close, r.x + r.w - 36, r.y + 10, 20, SECONDARY);
            }
            if entry.count > 1 {
                let mut text = Text::default();
                let _ = write!(text, "{}", entry.count);
                fitted(
                    c,
                    r.x + r.w - 48,
                    r.y + 38,
                    36,
                    text.as_str(),
                    Font::Small,
                    MINT,
                );
            }
        }
    }
    c.set_clip(saved);
}

pub(crate) fn banner(c: &mut Canvas<'_>, ui: &UiState, now: u64, b: crate::Backdrop<'_>) {
    let Some(entry) = ui.notification_banner(now) else {
        return;
    };
    let saved = (c.opacity, c.offset_y);
    let progress = ui.notification_banner_progress(now);
    c.opacity = (u16::from(saved.0) * u16::from(progress) / 255) as u8;
    c.offset_y -= i32::from(255 - progress) * 12 / 255;
    let r = ui.notification_banner_rect();
    Material::Overlay.paint(c, r, 22, Some(b), ui.high_contrast);
    fitted(
        c,
        r.x + 16,
        r.y + 11,
        r.w - 32,
        if entry.origin() == gen_app_contract::notifications::Origin::System {
            "SYSTÈME"
        } else {
            ui.app_label(entry.source)
        },
        Font::Small,
        MINT,
    );
    fitted(
        c,
        r.x + 16,
        r.y + 34,
        r.w - 32,
        entry.title.as_str(),
        Font::Label,
        INK,
    );
    fitted(
        c,
        r.x + 16,
        r.y + 61,
        r.w - 32,
        entry.body.as_str(),
        Font::Small,
        SECONDARY,
    );
    c.opacity = saved.0;
    c.offset_y = saved.1;
}

/// Compact category cards share the same Canvas path on CPU and GPU. Only
/// generic public titles are read for the lock-screen projection.
pub(crate) fn summaries(
    c: &mut Canvas<'_>,
    ui: &UiState,
    now: u64,
    b: crate::Backdrop<'_>,
    locked: bool,
) {
    use gen_app_contract::notifications::Origin;
    let l = ui.launcher_layout(now);
    if !locked && (l.progress != 0 || l.communication_progress != 0 || ui.home_search_visible()) {
        return;
    }
    if locked && ui.lock_progress(now) != 0 {
        return;
    }
    for (slot, origin) in [Origin::System, Origin::Application]
        .into_iter()
        .enumerate()
    {
        let entry = ui.notification_origin(origin);
        let pending = if origin == Origin::Application {
            usize::from(ui.push_pending_count())
        } else {
            0
        };
        if entry.is_none() && pending == 0 {
            continue;
        }
        let r = if locked {
            Rect::new(48, 274 + slot as i32 * 76, crate::WIDTH as i32 - 96, 66)
        } else {
            ui.notification_summary_rect(now, slot)
        };
        if r.h < 32 {
            continue;
        }
        Material::Card.paint(c, r, 18, Some(b), ui.high_contrast);
        let label = match origin {
            Origin::System => ui.language().choose("SYSTÈME", "SYSTEM"),
            Origin::Application => ui.language().choose("APPLICATIONS", "APPLICATIONS"),
        };
        let title = if let Some(entry) = entry.filter(|entry| !locked && entry.private) {
            entry.title.as_str()
        } else {
            ui.language().choose("Contenu masqué", "Content hidden")
        };
        fitted(c, r.x + 14, r.y + 7, r.w - 56, label, Font::Small, MINT);
        fitted(c, r.x + 14, r.y + 28, r.w - 50, title, Font::Caption, INK);
        let count = ui.notification_count_origin(origin) + pending;
        let mut text = Text::default();
        let _ = write!(text, "{count}");
        fitted(
            c,
            r.x + r.w - 32,
            r.y + 9,
            24,
            text.as_str(),
            Font::Small,
            SECONDARY,
        );
    }
}
