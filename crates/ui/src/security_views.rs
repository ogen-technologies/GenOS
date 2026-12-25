use crate::{
    Canvas, Font, Rect,
    components::*,
    icons::Icon,
    layout,
    state::{Modal, UiState},
    theme::*,
    view_model as vm,
};
use gen_shell::Shell;

pub fn activity(c: &mut Canvas<'_>, ui: &UiState, shell: &Shell, offset: i32) {
    crate::views::title(c, ui, ui.tr("Activité"));
    let log = shell.policy().audit();
    crate::materials::Material::Card.paint(
        c,
        Rect::new(24, 152, 432, 82),
        24,
        None,
        ui.high_contrast,
    );
    label(
        c,
        44,
        167,
        format_args!("{}", log.len()),
        Font::Heading,
        MINT,
    );
    c.text(107, 171, ui.tr("décisions conservées"), Font::Label, INK);
    c.text(
        108,
        197,
        ui.tr("Le contenu de vos données reste privé."),
        Font::Small,
        MUTED,
    );
    c.text(25, 258, ui.tr("DÉCISIONS RÉCENTES"), Font::Small, SECONDARY);
    if log.is_empty() {
        c.text(
            42,
            308,
            ui.tr("Aucune décision pour le moment."),
            Font::Body,
            MUTED,
        );
    }
    let list = layout::ListLayout::ACTIVITY;
    let clip = c.clip();
    c.clip_content(list.viewport);
    for i in list.visible(log.len(), offset) {
        if let Some(event) = log.newest(i) {
            let r = list.row(i, offset);
            let y = r.y + 8;
            let (name, color) = vm::event(event.kind);
            c.circle(38, y + 14, 5, color, 220);
            fitted(c, 58, y, 310, ui.tr(name), Font::Label, INK);
            let app = event.app.map_or(ui.tr("Système"), |subject| {
                shell
                    .applications()
                    .by_subject(subject)
                    .map_or(ui.tr("Application retirée"), |r| ui.app_label(r.id))
            });
            let mut detail = Text::default();
            use core::fmt::Write;
            let _ = write!(detail, "{app}");
            if let Some(resource) = event.resource {
                let _ = write!(detail, " · {}", ui.tr(vm::resource_name(resource)));
            }
            fitted(c, 58, y + 27, 372, detail.as_str(), Font::Small, MUTED);
            label(
                c,
                384,
                y + 2,
                format_args!("{:02}:{:02}", event.time / 60, event.time % 60),
                Font::Small,
                MUTED,
            );
        }
    }
    c.set_clip(clip);
    list_scrollbar(c, list, log.len(), offset);
}

pub fn preferences(c: &mut Canvas<'_>, ui: &UiState, blurred: crate::Backdrop<'_>) {
    use layout::appearance as geometry;
    let sheet = geometry::PANEL;
    glass(c, sheet, blurred, ui.high_contrast);
    round_button(
        c,
        layout::close(Modal::Preferences),
        Icon::Close,
        SECONDARY,
        false,
    );
    {
        c.text(
            36,
            geometry::CAPTION_Y,
            ui.tr("PERSONNALISATION"),
            Font::Small,
            MINT,
        );
        c.text(
            36,
            geometry::TITLE_Y,
            ui.tr("Affichage"),
            Font::Heading,
            INK,
        );
        let tr = |fr, en| ui.language().choose(fr, en);
        c.text(
            36,
            geometry::QUALITY_Y,
            tr("Qualité graphique", "Graphics quality"),
            Font::Small,
            SECONDARY,
        );
        for (i, mode) in gen_system::graphics::Mode::ALL.into_iter().enumerate() {
            let r = layout::appearance::graphics_choice(i);
            let active = ui.graphics_mode() == mode;
            let (icon, name) = match mode {
                gen_system::graphics::Mode::Maximum => (Icon::Sun, tr("Maximum", "Maximum")),
                gen_system::graphics::Mode::Balanced => (Icon::Grid, tr("Équilibré", "Balanced")),
                gen_system::graphics::Mode::Low => (Icon::Leaf, tr("Économe", "Low")),
            };
            round_button(c, r, icon, if active { MINT } else { SECONDARY }, active);
            c.centered(
                Rect::new(r.x - 38, r.y + 54, 124, 22),
                name,
                Font::Small,
                if active { MINT } else { SECONDARY },
            );
        }
        for (r, title, subtitle, on) in [
            (
                layout::MOTION,
                ui.tr("Animations"),
                if ui.graphics_mode().minimal_motion() {
                    tr("Profil Économe", "Low profile")
                } else if ui.reduced_motion {
                    ui.tr("Réduites")
                } else {
                    ui.tr("Activées")
                },
                !ui.reduced_motion,
            ),
            (
                layout::CONTRAST,
                ui.tr("Transparence"),
                if ui.high_contrast {
                    ui.tr("Contraste renforcé")
                } else {
                    ui.tr("Verre")
                },
                !ui.high_contrast,
            ),
        ] {
            c.round_rect(r, 18, INK, 9);
            c.text(r.x + 16, r.y + 4, title, Font::Label, INK);
            c.text(r.x + 16, r.y + 29, subtitle, Font::Small, MUTED);
            toggle(c, r.x + r.w - 62, r.y + 12, on, MINT);
        }
        c.text(
            36,
            geometry::NAVIGATION_Y,
            ui.tr("Changement de vue"),
            Font::Label,
            INK,
        );
        for (i, animation) in crate::navigation::Animation::ALL.into_iter().enumerate() {
            let r = layout::navigation_choice(i);
            let active = ui.desktop.navigation_animation() == animation;
            let icon = match animation {
                crate::navigation::Animation::Slide => Icon::Arrow,
                crate::navigation::Animation::Fade => Icon::Sun,
                crate::navigation::Animation::None => Icon::Close,
            };
            round_button(c, r, icon, if active { MINT } else { SECONDARY }, active);
            c.centered(
                Rect::new(r.x - 36, r.y + 56, 120, 22),
                ui.tr(animation.label()),
                Font::Small,
                if active { MINT } else { SECONDARY },
            );
        }
        let strength = ui.desktop.glass_refraction();
        c.text(
            36,
            geometry::OPTICS_Y,
            ui.tr("Réfraction du verre"),
            Font::Label,
            INK,
        );
        if !ui.graphics_mode().optics() {
            c.text(
                36,
                geometry::OPTICS_STATUS_Y,
                tr("Disponible en Maximum", "Available in Maximum"),
                Font::Small,
                MUTED,
            );
        } else if ui.high_contrast {
            c.text(
                36,
                geometry::OPTICS_STATUS_Y,
                ui.tr("Contraste prioritaire"),
                Font::Small,
                MUTED,
            );
        } else {
            label(
                c,
                36,
                geometry::OPTICS_STATUS_Y,
                format_args!("{} %", strength),
                Font::Small,
                MINT,
            );
        }
        crate::views::application_icon(
            c,
            ui,
            layout::appearance::PREVIEW,
            gen_desktop::catalog::AppId::Camera,
            false,
            Some(blurred),
        );
        let opacity = c.opacity;
        if !ui.graphics_mode().optics() {
            c.opacity = opacity / 2;
        }
        let track = layout::appearance::TRACK;
        c.round_rect(track, 2, INK, 35);
        c.round_rect(
            Rect::new(
                track.x,
                track.y,
                track.w * i32::from(strength) / 100,
                track.h,
            ),
            2,
            MINT,
            230,
        );
        c.round_rect(layout::appearance::thumb(strength), 12, INK, 255);
        for (i, (level, name)) in gen_desktop::appearance::REFRACTION_PRESETS
            .iter()
            .enumerate()
        {
            let r = layout::appearance::preset(i);
            let active = strength == *level;
            round_button(
                c,
                r,
                if *level == 0 { Icon::Close } else { Icon::Sun },
                if active { MINT } else { SECONDARY },
                active,
            );
            c.centered(
                Rect::new(r.x - 40, r.y + 38, 116, 18),
                name,
                Font::Small,
                if active { MINT } else { SECONDARY },
            );
        }
        c.opacity = opacity;
        c.text(
            36,
            geometry::HANDEDNESS_Y,
            tr("Main préférée", "Preferred hand"),
            Font::Small,
            SECONDARY,
        );
        for (i, handedness) in gen_desktop::Handedness::ALL.into_iter().enumerate() {
            let r = geometry::handedness_choice(i);
            let active = ui.desktop.handedness() == handedness;
            flat_surface(c, r, 18, Some(blurred), ui.high_contrast, active);
            let name = match handedness {
                gen_desktop::Handedness::Right => tr("Droitier", "Right-handed"),
                gen_desktop::Handedness::Left => tr("Gaucher", "Left-handed"),
            };
            c.centered(
                Rect::new(r.x + 8, r.y + 12, r.w - 16, 24),
                name,
                Font::Label,
                if active { MINT } else { INK },
            );
        }
    }
}
