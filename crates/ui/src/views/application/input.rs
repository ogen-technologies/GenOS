use super::*;
pub(super) fn draw(c: &mut Canvas<'_>, p: &Presentation<'_>, node: &Node, r: Rect) {
    let focused = !p.preview && p.ui.app_input_focus == Some(node.id);
    nodes::surface(c, p, r, 0, 18);
    if focused {
        c.round_rect(
            Rect::new(r.x + 18, r.y + r.h - 2, r.w - 36, 2),
            1,
            p.accent,
            190,
        );
    }
    let text = if focused {
        p.ui.app_input.as_str()
    } else {
        p.ui.application_input_text(p.app, node)
    };
    let prominent = node.kind == NodeKind::PhoneInput
        && node.style_value() == gen_app_contract::scene::style::PhoneStyle::Display as u16;
    let prepared = p
        .text_cache
        .and_then(|cache| cache.get(node.id))
        .filter(|_| text == node.text.as_str());
    let font = if let Some(m) = prepared {
        m.font
    } else if prominent && crate::typography::width(text, Font::Heading) <= r.w - 44 {
        Font::Heading
    } else {
        Font::Body
    };
    let inset = 18;
    let width = (r.w - inset * 2).max(1);
    let x = r.x + inset;
    let mut y = if node.kind == NodeKind::TextArea {
        r.y + inset
    } else {
        r.y + (r.h - font.height()) / 2
    };
    if text.is_empty() && !focused {
        let label = if node.kind == NodeKind::PhoneInput {
            "Numéro"
        } else {
            "Écrire…"
        };
        if prominent {
            centered_fitted(c, r.inset(inset), label, font, MUTED);
        } else {
            fitted(c, x, y, width, label, font, MUTED);
        }
    } else if node.kind == NodeKind::TextArea {
        let mut start = 0;
        let mut lines = prepared.map(|m| m.lines());
        while start < text.len() && y < r.y + r.h - inset {
            let end = lines.as_mut().and_then(Iterator::next).unwrap_or_else(|| {
                start + layout::application::line_end(&text[start..], width, font)
            });
            c.text(x, y, &text[start..end], font, INK);
            start = end;
            y += font.height() + 8;
        }
        if focused && p.ui.keyboard.caret_visible(p.now) && !p.ui.closing {
            let (cx, cy) = prepared.map_or_else(
                || layout::application::caret(text, p.ui.app_input.cursor(), width),
                |m| m.caret(p.ui.app_input.cursor()),
            );
            c.round_rect(
                Rect::new(x + cx, r.y + inset + cy, 2, font.height()),
                1,
                p.accent,
                240,
            );
        }
    } else if focused {
        let (start, end) = prepared.map_or_else(
            || layout::text_window_font(&p.ui.app_input, width, font),
            |m| m.window(p.ui.app_input.cursor(), width),
        );
        let x = if prominent {
            r.x + (r.w
                - prepared.map_or_else(
                    || crate::typography::width(&text[start..end], font),
                    |m| m.width(start, end),
                ))
                / 2
        } else {
            x
        };
        c.text(x, y, &text[start..end], font, INK);
        if p.ui.keyboard.caret_visible(p.now) && !p.ui.closing {
            let caret = x + prepared.map_or_else(
                || crate::typography::width(&text[start..p.ui.app_input.cursor()], font),
                |m| m.width(start, p.ui.app_input.cursor()),
            );
            c.round_rect(
                Rect::new(caret, y + 1, 2, font.height() - 2),
                1,
                p.accent,
                240,
            );
        }
    } else if prominent {
        crate::components::centered_prepared(c, r.inset(inset), text, font, INK, prepared);
    } else {
        crate::components::fitted_prepared(c, x, y, width, text, font, INK, prepared);
    }
}
