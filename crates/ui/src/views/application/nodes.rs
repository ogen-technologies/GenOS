use super::*;
pub(super) fn surface(c: &mut Canvas<'_>, p: &Presentation<'_>, r: Rect, kind: u16, radius: i32) {
    flat_surface(c, r, radius, p.backdrop, p.ui.high_contrast, kind == 1);
    if kind == 2 {
        c.round_rect(r.inset(1), (radius - 1).max(0), p.accent, 24);
    }
}
pub(super) fn draw(c: &mut Canvas<'_>, p: &Presentation<'_>, node: &Node, r: Rect) {
    let value = node.style_value();
    match node.kind {
        NodeKind::Vector => p.ui.presentation_vectors(p.app).draw(
            c,
            p.app,
            node,
            r,
            p.ui.presentation_vector_image(p.app),
        ),
        NodeKind::Surface | NodeKind::Canvas => surface(c, p, r, value, 24),
        NodeKind::Command => {
            surface(c, p, r, 0, 14);
            if !p.preview
                && p.ui.pressed(Action::AppEvent(
                    p.app,
                    gen_app_contract::scene::AppEvent::Activate(node.id),
                ))
            {
                c.round_rect(r.inset(1), 13, p.accent, 24);
            }
            crate::components::centered_prepared(
                c,
                r.inset(10),
                node.text.as_str(),
                Font::Label,
                INK,
                p.metrics(node, Font::Label),
            );
        }
        NodeKind::Symbol => p.symbol(c, value, r, p.tone(value)),
        NodeKind::Text => {
            let (font, color, centered) = match value {
                0 => (Font::Title, INK, false),
                1 => (Font::Small, SECONDARY, false),
                2 => (Font::Body, INK, false),
                3 => (Font::Caption, SECONDARY, false),
                4 => (Font::Small, MUTED, false),
                5 => (Font::Body, p.accent, false),
                6 => (Font::Hero, INK, true),
                7 => (Font::Small, p.accent, true),
                8 => (Font::Caption, SECONDARY, true),
                _ => (Font::Body, INK, true),
            };
            if centered {
                crate::components::centered_prepared(
                    c,
                    r,
                    node.text.as_str(),
                    font,
                    color,
                    p.metrics(node, font),
                );
            } else {
                crate::components::fitted_prepared(
                    c,
                    r.x,
                    r.y + (r.h - font.height()) / 2,
                    r.w,
                    node.text.as_str(),
                    font,
                    color,
                    p.metrics(node, font),
                );
            }
        }
        NodeKind::Row => {
            surface(c, p, r, 0, 18);
            if !p.preview
                && p.ui.pressed(Action::AppEvent(
                    p.app,
                    gen_app_contract::scene::AppEvent::Activate(node.id),
                ))
            {
                c.round_rect(r.inset(1), 17, p.accent, 16);
            }
            let size = 36;
            p.symbol(
                c,
                value,
                Rect::new(r.x + 14, r.y + (r.h - size) / 2, size, size),
                p.accent,
            );
            let font = Font::Label;
            crate::components::fitted_prepared(
                c,
                r.x + size + 28,
                r.y + (r.h - font.height()) / 2,
                r.w - size - 70,
                node.text.as_str(),
                font,
                INK,
                p.metrics(node, font),
            );
            icons::draw(
                c,
                Icon::Arrow,
                r.x + r.w - 28,
                r.y + (r.h - 16) / 2,
                16,
                MUTED,
            );
        }
        NodeKind::Action => {
            let tone = p.tone(value);
            let pressed = !p.preview
                && p.ui.pressed(Action::AppEvent(
                    p.app,
                    gen_app_contract::scene::AppEvent::Activate(node.id),
                ));
            let r = if pressed { r.inset(2) } else { r };
            Material::Control.paint(c, r, r.w / 2, p.backdrop, p.ui.high_contrast);
            if pressed {
                c.round_rect(r.inset(1), r.w / 2 - 1, tone, 24);
            }
            let inset = r.w / 4;
            p.symbol(c, value, r.inset(inset), tone);
        }
        NodeKind::Key => {
            surface(c, p, r, 0, r.w / 2);
            if !p.preview
                && p.ui.pressed(Action::AppEvent(
                    p.app,
                    gen_app_contract::scene::AppEvent::Activate(node.id),
                ))
            {
                c.round_rect(r, r.w / 2, p.accent, 35);
            }
            let font = Font::Heading;
            crate::components::centered_prepared(
                c,
                Rect::new(r.x, r.y + 6, r.w, r.h * 2 / 3),
                node.text.as_str(),
                font,
                INK,
                p.metrics(node, font),
            );
            {
                let letters = match node.text.as_str() {
                    "2" => "ABC",
                    "3" => "DEF",
                    "4" => "GHI",
                    "5" => "JKL",
                    "6" => "MNO",
                    "7" => "PQRS",
                    "8" => "TUV",
                    "9" => "WXYZ",
                    "0" => "+",
                    _ => "",
                };
                c.centered(
                    Rect::new(r.x, r.y + r.h - 23, r.w, 18),
                    letters,
                    Font::Small,
                    MUTED,
                );
            }
        }
        NodeKind::TextInput | NodeKind::TextArea | NodeKind::PhoneInput | NodeKind::Field => {
            input::draw(c, p, node, r)
        }
        NodeKind::Button => {
            surface(c, p, r, 2, r.w / 2);
            crate::components::centered_prepared(
                c,
                r.inset(6),
                node.text.as_str(),
                Font::Title,
                INK,
                p.metrics(node, Font::Title),
            );
        }
        NodeKind::Label => crate::components::centered_prepared(
            c,
            r,
            node.text.as_str(),
            Font::Title,
            INK,
            p.metrics(node, Font::Title),
        ),
        NodeKind::Progress => {
            c.round_rect(r, r.h / 2, SECONDARY, 40);
            c.round_rect(
                Rect::new(r.x, r.y, r.w * i32::from(node.value) / 1000, r.h),
                r.h / 2,
                p.accent,
                230,
            );
        }
    }
}
