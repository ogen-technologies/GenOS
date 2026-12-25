//! Shared settings motion retains route geometry, never secret pixel surfaces.
use super::*;
use crate::{layout::settings as g, state::connectivity::Selection};
use core::fmt::Write;
pub(super) fn draw(
    c: &mut Canvas<'_>,
    ui: &UiState,
    screen: Screen,
    area: Rect,
    origin: i32,
    now: u64,
) {
    if let Some(motion) = ui.connections.motion.filter(|m| m.active(now)) {
        let alpha = c.opacity;
        let offset = c.offset_y;
        for pose in motion
            .layers(now)
            .into_iter()
            .flatten()
            .filter(|p| p.weight > 0)
        {
            c.opacity = (i32::from(alpha) * pose.weight / 1024) as u8;
            c.offset_y = offset + pose.y;
            let active = pose.route == ui.connections.selection;
            let origin = if active {
                origin
            } else if pose.route == Selection::List {
                area.y - ui.connectivity_list_restore_offset()
            } else {
                area.y
            };
            layer(c, ui, screen, area, origin, (pose.route, active));
        }
        c.opacity = alpha;
        c.offset_y = offset;
    } else {
        layer(
            c,
            ui,
            screen,
            area,
            origin,
            (ui.connections.selection, true),
        );
    }
}
fn layer(
    c: &mut Canvas<'_>,
    ui: &UiState,
    screen: Screen,
    area: Rect,
    origin: i32,
    presentation: (Selection, bool),
) {
    let (selection, active) = presentation;
    let start = origin + g::static_height(screen) + g::GROUP_HEIGHT;
    let count = if active {
        ui.connectivity_row_count(screen)
    } else {
        ui.connection_content_count(screen, selection)
    };
    if count == 0 {
        return;
    }
    Material::Card.paint(
        c,
        Rect::new(area.x, start, area.w, count as i32 * g::ROW_HEIGHT),
        22,
        None,
        ui.high_contrast,
    );
    let first = ((area.y - start).max(0) / g::ROW_HEIGHT) as usize;
    let end = ((area.y + area.h - start).max(0) / g::ROW_HEIGHT + 1) as usize;
    for index in first..end.min(count) {
        let Some(row) = (if active {
            ui.connectivity_row(screen, index)
        } else {
            ui.connection_content_row(screen, index, selection)
        }) else {
            continue;
        };
        let rect = Rect::new(
            area.x,
            start + index as i32 * g::ROW_HEIGHT,
            area.w,
            g::ROW_HEIGHT,
        );
        let pressed = row.action.is_some_and(|a| ui.pressed(a));
        if pressed {
            c.round_rect(rect.inset(3), 18, INK, 12);
        }
        let color = if row.destructive {
            RED
        } else if row.checked {
            MINT
        } else {
            INK
        };
        round_button(
            c,
            Rect::new(rect.x + 16, rect.y + 12, 40, 40),
            row.icon,
            if row.action.is_some() {
                color
            } else {
                SECONDARY
            },
            pressed,
        );
        fitted(
            c,
            rect.x + 72,
            rect.y + 8,
            (rect.w - 128).max(0),
            row.label.as_str(),
            Font::Label,
            color,
        );
        if matches!(row.field, Some(1 | 2)) {
            let mut hidden = Text::default();
            for _ in if !active {
                ""
            } else if row.field == Some(2) {
                ui.connectivity_secret(2)
            } else {
                ui.connectivity_secret(1)
            }
            .chars()
            {
                let _ = hidden.write_char('•');
            }
            fitted(
                c,
                rect.x + 72,
                rect.y + 36,
                (rect.w - 128).max(0),
                hidden.as_str(),
                Font::Small,
                SECONDARY,
            );
        } else {
            fitted(
                c,
                rect.x + 72,
                rect.y + 36,
                (rect.w - 128).max(0),
                row.detail.as_str(),
                Font::Small,
                SECONDARY,
            );
        }
        if row.field.is_some_and(|f| ui.connections.focus == Some(f)) {
            c.round_rect(
                Rect::new(rect.x + 72, rect.y + 58, (rect.w - 128).max(0), 2),
                1,
                MINT,
                220,
            );
        }
        if row.checked {
            icons::draw(c, Icon::Check, rect.x + rect.w - 42, rect.y + 22, 20, MINT);
        } else if row.action.is_some() {
            super::settings::arrow(c, rect);
        }
        if index + 1 < count {
            super::settings::separator(c, rect);
        }
    }
}
