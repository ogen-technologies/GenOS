//! Neutral flat glass: application colour belongs to the mark, not its shell.
use super::{Appearance, geometry::Geometry};
use crate::{Backdrop, Canvas, Rect, theme};

pub(super) fn draw(
    c: &mut Canvas<'_>,
    g: Geometry,
    appearance: Appearance,
    backdrop: Option<Backdrop<'_>>,
) {
    let r = Rect::new(g.x + 1, g.y + 1, g.size - 2, g.size - 2);
    let radius = r.w / 2;
    if appearance.high_contrast {
        c.round_rect(r, radius, theme::DEEP, 255);
    } else {
        if g.size >= 32
            && let Some(backdrop) = backdrop
        {
            let source = Rect::new(r.x + c.offset_x, r.y + c.offset_y, r.w, r.h);
            c.optical_glass(
                r,
                backdrop,
                source,
                radius,
                c.material_glass(appearance.refraction, theme::PANEL, 32, 24),
            );
        } else {
            c.round_rect(
                r,
                radius,
                c.glass_style().color(theme::PANEL),
                c.glass_style().opacity(32),
            );
        }
        c.round_rect(
            r,
            radius,
            theme::INK,
            if appearance.pressed { 24 } else { 9 },
        );
    }
    if g.size >= 32 && (appearance.high_contrast || c.glass_style().border() > 0) {
        c.stroke_circle(
            (g.x * 2 + g.size) * 128,
            (g.y * 2 + g.size) * 128,
            (g.size - 3) * 128,
            if appearance.high_contrast {
                176
            } else {
                176 * i32::from(c.glass_style().border())
            },
            theme::INK,
            if appearance.high_contrast {
                110
            } else if appearance.refraction > 0 && backdrop.is_some() {
                12
            } else {
                26
            },
        );
    }
}
