//! One Window surface, shared row geometry and no secret material in Canvas.
use super::*;
use crate::layout::key_portfolio::Rows;
pub(super) fn draw(
    c: &mut Canvas<'_>,
    ui: &UiState,
    screen: Screen,
    area: Rect,
    origin: i32,
    now: u64,
) {
    if let Some(motion) = ui.key_portfolio.motion.filter(|m| m.active(now)) {
        let opacity = c.opacity;
        let offset = c.offset_y;
        for layer in motion
            .layers(now)
            .into_iter()
            .flatten()
            .filter(|l| l.weight > 0)
        {
            c.opacity = (i32::from(opacity) * layer.weight / 1024) as u8;
            c.offset_y = offset + layer.y;
            content(c, ui, screen, area, origin, layer.route, now);
        }
        c.opacity = opacity;
        c.offset_y = offset;
    } else {
        content(c, ui, screen, area, origin, ui.key_portfolio.view, now);
    }
}
fn content(
    c: &mut Canvas<'_>,
    ui: &UiState,
    screen: Screen,
    area: Rect,
    origin: i32,
    view: crate::state::key_portfolio::View,
    now: u64,
) {
    let count = ui.key_portfolio_rows_for(view);
    let rows = Rows::new(area, origin, screen, count);
    Material::Card.paint(c, rows.bounds(), 22, None, ui.high_contrast);
    for index in rows.visible(c.offset_y) {
        let r = rows.row(index);
        let Some(row) = ui.key_portfolio_row_for(index, view) else {
            continue;
        };
        let action = row.control.map(Action::KeyPortfolio);
        let pressed = action.is_some_and(|a| ui.pressed(a));
        if pressed {
            c.round_rect(r.inset(3), 18, INK, 12);
        }
        let color = if row.destructive {
            RED
        } else if row.control.is_some() {
            INK
        } else {
            SECONDARY
        };
        round_button(
            c,
            Rect::new(r.x + 12, r.y + 12, 40, 40),
            row.icon,
            if row.destructive { RED } else { MINT },
            pressed,
        );
        fitted(
            c,
            r.x + 68,
            r.y + 10,
            r.w - 84,
            row.label.as_str(),
            Font::Label,
            color,
        );
        if let Some(field) = row.input {
            input(
                c,
                ui,
                field,
                Rect::new(r.x + 64, r.y + 30, r.w - 76, 29),
                now,
            );
        } else {
            fitted(
                c,
                r.x + 68,
                r.y + 37,
                r.w - 84,
                row.detail.as_str(),
                Font::Small,
                SECONDARY,
            );
        }
        if index + 1 < count {
            c.round_rect(Rect::new(r.x + 68, r.y + r.h - 1, r.w - 84, 1), 0, INK, 14);
        }
    }
}

/// The field owns only editing policy; the common input method owns keyboard,
/// caret timing, clipping and pointer cancellation.
fn input(c: &mut Canvas<'_>, ui: &UiState, field: u8, bounds: Rect, now: u64) {
    let Some((value, cursor, focused)) = ui.key_portfolio_input(field) else {
        return;
    };
    Material::Inset.paint(c, bounds, 9, None, ui.high_contrast);
    let text = Rect::new(
        bounds.x + 8,
        bounds.y + 5,
        bounds.w - 16,
        Font::Small.height(),
    );
    let before = &value[..cursor];
    let dx = (crate::typography::width(before, Font::Small) - text.w + 4).max(0);
    let clip = c.clip();
    c.clip_content(text);
    c.text(text.x - dx, text.y, value, Font::Small, INK);
    if focused && ui.keyboard.caret_visible(now) {
        c.round_rect(
            Rect::new(
                text.x - dx + crate::typography::width(before, Font::Small),
                text.y,
                2,
                text.h,
            ),
            0,
            MINT,
            255,
        );
    }
    c.set_clip(clip);
}
