//! Consent uses the shared glass material, bounded rows and the native scroll.
use super::*;
use crate::layout::action_center::{self as geometry, ALLOW, CANCEL, PANEL, REMEMBER};
pub(super) fn draw(c: &mut Canvas<'_>, ui: &UiState, b: crate::Backdrop<'_>, now: u64) {
    let center = &ui.action_center;
    if !center.active() || ui.session_covered() {
        return;
    }
    let opacity = c.opacity;
    c.opacity = (u16::from(opacity) * u16::from(center.alpha(now, ui.reduced_motion)) / 255) as u8;
    c.round_rect(layout::CANVAS, 0, 0, 92);
    Material::Overlay.paint(c, PANEL, 24, Some(b), ui.high_contrast);
    if let Some(r) = &center.review {
        fitted(
            c,
            40,
            164,
            400,
            r.descriptor.title.as_str(),
            Font::Title,
            INK,
        );
        fitted(
            c,
            40,
            204,
            400,
            r.caller_name.as_str(),
            Font::Label,
            SECONDARY,
        );
        fitted(
            c,
            40,
            232,
            400,
            r.descriptor.application.as_str(),
            Font::Label,
            MINT,
        );
        let clip = c.clip();
        c.clip_content(center.area());
        let mut y = 278 - center.scroll.offset();
        for (i, p) in r.descriptor.parameters.iter().enumerate() {
            if let Some(p) = p {
                c.text(40, y, p.key.as_str(), Font::Small, SECONDARY);
                if let Some(value) = r.invocation.argument(i) {
                    match value {
                        gen_app_contract::actions::Value::Text(t) => {
                            let split = t
                                .as_str()
                                .char_indices()
                                .nth(36)
                                .map_or(t.as_str().len(), |(i, _)| i);
                            fitted(c, 40, y + 21, 396, &t.as_str()[..split], Font::Small, INK);
                            fitted(c, 40, y + 41, 396, &t.as_str()[split..], Font::Small, INK);
                        }
                        gen_app_contract::actions::Value::Integer(v) => {
                            label(c, 40, y + 21, format_args!("{v}"), Font::Label, INK)
                        }
                        gen_app_contract::actions::Value::Boolean(v) => {
                            c.text(40, y + 21, if v { "Oui" } else { "Non" }, Font::Label, INK)
                        }
                    }
                }
                y += geometry::PARAMETER_STEP;
            }
        }
        c.text(
            40,
            y,
            "Paramètres transmis à cette application",
            Font::Small,
            SECONDARY,
        );
        c.text(
            40,
            y + 24,
            if r.descriptor.result.is_some() {
                "Résultat renvoyé à l’application appelante"
            } else {
                "Aucune donnée renvoyée"
            },
            Font::Small,
            SECONDARY,
        );
        y += 56;
        for resource in gen_policy::Resource::ALL {
            if r.descriptor.permissions.contains(resource) {
                c.text(
                    40,
                    y,
                    crate::view_model::resource_name(resource),
                    Font::Small,
                    INK,
                );
                y += 28;
            }
        }
        c.set_clip(clip);
        Material::Inset.paint(c, REMEMBER, 16, Some(b), ui.high_contrast);
        c.text(54, 564, "Mémoriser cette autorisation", Font::Small, INK);
        c.circle(
            414,
            572,
            9,
            if center.remember { MINT } else { SECONDARY },
            255,
        );
        round_button(c, CANCEL, Icon::Close, SECONDARY, false);
        round_button(c, ALLOW, Icon::Check, MINT, center.busy);
        c.centered(
            Rect::new(64, 673, 96, 20),
            "Annuler",
            Font::Small,
            SECONDARY,
        );
        c.centered(Rect::new(320, 673, 96, 20), "Autoriser", Font::Small, MINT);
    } else {
        c.text(40, 164, "Actions entre applications", Font::Title, INK);
        let clip = c.clip();
        c.clip_content(center.area());
        if center.rows().count() == 0 {
            c.text(
                40,
                236,
                "Aucune autorisation mémorisée",
                Font::Label,
                SECONDARY,
            );
        }
        for (i, g) in center.rows().enumerate() {
            let y = geometry::row(i, center.scroll.offset()).y;
            if y + 64 < center.area().y || y >= center.area().y + center.area().h {
                continue;
            }
            fitted(c, 40, y, 350, ui.app_label(g.caller), Font::Label, INK);
            fitted(
                c,
                40,
                y + 25,
                280,
                ui.app_label(g.target),
                Font::Small,
                SECONDARY,
            );
            fitted(
                c,
                40,
                y + 44,
                350,
                ui.action_title(g.target, g.action).unwrap_or("Action"),
                Font::Small,
                MINT,
            );
            icons::draw(c, Icon::Trash, 408, y + 18, 24, RED);
        }
        c.set_clip(clip);
        round_button(c, CANCEL, Icon::Close, SECONDARY, false);
    }
    let max = center.max();
    if max > 0 {
        let area = center.area();
        let h = (area.h * area.h / (area.h + max)).max(24);
        c.round_rect(
            Rect::new(
                area.x + area.w - 2,
                area.y + (area.h - h) * center.scroll.offset() / max,
                2,
                h,
            ),
            1,
            SECONDARY,
            128,
        );
    }
    c.opacity = opacity;
}
