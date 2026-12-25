//! Bounded board geometry. Editing preserves positions; its toolbar is outside the grid.
use crate::{Rect, launcher_space::LauncherLayout};
use gen_desktop::widgets::{CAPACITY, Plan};

pub fn cells(plan: &Plan) -> [u8; CAPACITY] {
    core::array::from_fn(|slot| plan.items[slot].map_or(u8::MAX, |w| w.cell))
}

pub fn scroll_max(plan: &Plan, viewport: Rect) -> i32 {
    let rows = plan
        .items
        .iter()
        .flatten()
        .map(|w| i32::from(w.cell / 4 + w.height))
        .max()
        .unwrap_or(0);
    (rows
        * if crate::layout::desktop::ENABLED {
            ((viewport.w + 12) / 4).min(96)
        } else {
            (viewport.w + 12) / 4
        }
        - 12
        - viewport.h)
        .max(0)
}

pub fn cell_at(l: LauncherLayout, scroll: i32, x: i32, y: i32) -> Option<u8> {
    let viewport = l.widgets_viewport();
    if !viewport.contains(x, y) {
        return None;
    }
    Some(drag_cell(l, scroll, x, y))
}
/// Pointer capture survives the viewport edge; logical coordinates clamp only
/// after scroll has been included. Used with the grabbed card's anchor.
pub fn drag_cell(l: LauncherLayout, scroll: i32, x: i32, y: i32) -> u8 {
    let vp = l.widgets_viewport();
    let row = ((y - vp.y + scroll).max(0) / l.widget_step())
        .min((gen_desktop::widgets::CELLS / 4 - 1) as i32);
    let physical = ((x - vp.x) / l.widget_column_step()).clamp(0, 3);
    let column = if l.handedness.mirrored() {
        3 - physical
    } else {
        physical
    };
    (row * 4 + column) as u8
}
pub fn retained_drag_cell(l: LauncherLayout, scroll: i32, x: i32, y: i32, previous: u8) -> u8 {
    let step = l.widget_step();
    let column_step = l.widget_column_step();
    let vp = l.widgets_viewport();
    let column = if l.handedness.mirrored() {
        3 - previous % 4
    } else {
        previous % 4
    };
    let old = Rect::new(
        vp.x + i32::from(column) * column_step,
        vp.y + i32::from(previous / 4) * step - scroll,
        column_step,
        step,
    );
    if old.inset(-12).contains(x, y) {
        previous
    } else {
        drag_cell(l, scroll, x, y)
    }
}

pub fn remove(rect: Rect, handedness: gen_desktop::Handedness) -> Rect {
    let x = if handedness.mirrored() {
        rect.x
    } else {
        rect.x + rect.w - 44
    };
    Rect::new(x, rect.y, 44, 44)
}
/// Physical lower-right corner in both hand modes; glyphs are never mirrored.
pub fn resize(rect: Rect) -> Rect {
    Rect::new(rect.x + rect.w - 44, rect.y + rect.h - 44, 44, 44)
}

pub fn done(l: LauncherLayout) -> Rect {
    Rect::new(l.content.x + l.content.w - 108, l.content.y, 108, 44)
}
pub fn add(l: LauncherLayout) -> Rect {
    Rect::new(done(l).x - 52, l.content.y, 44, 44)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gen_desktop::{data::Field, widgets::Widget};
    #[test]
    fn edit_projection_keeps_all_original_cells_and_wide_cards_aligned() {
        for wide in 0..=6 {
            let mut plan = Plan {
                version: 1,
                items: [None; CAPACITY],
            };
            let mut at = 0;
            for (slot, item) in plan.items.iter_mut().enumerate() {
                if at >= CAPACITY {
                    break;
                }
                let mut w = Widget::new(Field::Uptime, at as u8);
                w.span = if slot < wide { 2 } else { 1 };
                at += usize::from(w.span);
                *item = Some(w);
            }
            let positions = cells(&plan);
            let mut occupied = [false; CAPACITY];
            for (slot, w) in plan.items.iter().enumerate() {
                let Some(w) = w else { continue };
                let c = usize::from(positions[slot]);
                assert_eq!(c, usize::from(w.cell));
                assert!(c + usize::from(w.span) <= CAPACITY);
                assert!(w.span != 2 || c % 2 == 0);
                for flag in &mut occupied[c..c + usize::from(w.span)] {
                    assert!(!*flag);
                    *flag = true;
                }
            }
        }
    }
}
