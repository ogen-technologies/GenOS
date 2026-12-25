//! Cell grid backed by the common glyph atlas, with one clip and no frame allocation.
use super::*;
use crate::state::terminal::{Button, CELL, Grid, ROW};
fn cells(c: &mut Canvas<'_>, x: i32, y: i32, line: &str, color: u32) {
    let mut buf = [0; 4];
    for (i, ch) in line.chars().enumerate() {
        if ch != ' ' {
            c.centered(
                Rect::new(x + i as i32 * CELL, y, CELL, ROW),
                ch.encode_utf8(&mut buf),
                Font::Caption,
                color,
            );
        }
    }
}
pub(super) fn review(c: &mut Canvas<'_>, ui: &UiState) {
    let Some(t) = ui.terminal.tab() else { return };
    let language = ui.system.settings.language;
    c.centered(
        Rect::new(32, 113, 416, 36),
        language.choose("Terminal · Autoriser une fois", "Terminal · Allow once"),
        Font::Label,
        AMBER,
    );
    // ASCII only. Do not elide the target of an administrative operation.
    const COLUMNS: usize = 32;
    const _: () = assert!(gen_system::terminal::REVIEW_BYTES <= 3 * COLUMNS);
    let panel = Rect::new(48, 150, 384, 70);
    c.round_rect(panel, 12, DEEP, 218);
    let lines = t.review.as_bytes().chunks(COLUMNS);
    let first_y = panel.y + (panel.h - lines.len() as i32 * ROW) / 2;
    for (i, line) in lines.enumerate() {
        if let Ok(s) = core::str::from_utf8(line) {
            let x = panel.x + (panel.w - line.len() as i32 * CELL) / 2;
            cells(c, x, first_y + i as i32 * ROW, s, INK)
        }
    }
    if ui.system.method == gen_system::credential::Method::Passphrase
        && ui.system.input.as_bytes().is_empty()
    {
        c.centered(
            Rect::new(32, 258, 416, 44),
            language.choose(
                "Saisissez votre phrase de déverrouillage",
                "Enter your unlock passphrase",
            ),
            Font::Label,
            SECONDARY,
        );
    }
}
pub(super) fn draw(c: &mut Canvas<'_>, ui: &UiState, now: u64, active: bool) {
    let g = Grid::new(ui, now);
    let b = g.bounds;
    let clip = c.clip();
    // Immersive windows own the entire source, including the pixels behind
    // chrome and a translucent keyboard. Only a desktop child shares its target.
    if layout::desktop::ENABLED && !ui.terminal_fullscreen() {
        c.round_rect(b, 10, DEEP, 255);
    } else {
        c.round_rect(layout::CANVAS, 0, DEEP, 255);
    }
    c.clip_content(b);
    let Some(t) = ui.terminal.tab() else {
        c.set_clip(clip);
        return;
    };
    c.round_rect(Rect::new(b.x, b.y, b.w, 46), 10, PANEL, 255);
    for (key, r) in g.buttons(&ui.terminal) {
        let selected = key == Button::Tab(ui.terminal.active) || key == Button::Ctrl && t.ctrl;
        if selected {
            c.round_rect(r.inset(2), 9, MINT, if active { 32 } else { 14 })
        }
        let color = if selected && active { MINT } else { SECONDARY };
        let label = match key {
            Button::Tab(i) => {
                if r.w > 100 && selected {
                    "Terminal"
                } else {
                    ["1", "2", "3", "4"][i]
                }
            }
            Button::Full => {
                if ui.terminal.full {
                    "F1"
                } else {
                    "F2"
                }
            }
            Button::Escape => "Esc",
            Button::Ctrl => "Ctrl",
            Button::Complete => "Tab",
            Button::Symbol('|') => "|",
            Button::Symbol(_) => "/",
            Button::Left
            | Button::Right
            | Button::Up
            | Button::Down
            | Button::Add
            | Button::Copy
            | Button::Paste
            | Button::Close => {
                let icon = match key {
                    Button::Left => Icon::Back,
                    Button::Right => Icon::Arrow,
                    Button::Up => Icon::Shift,
                    Button::Down => Icon::Down,
                    Button::Add => Icon::Plus,
                    Button::Copy => Icon::Note,
                    Button::Paste => Icon::Clipboard,
                    _ => Icon::Close,
                };
                icons::draw(
                    c,
                    icon,
                    r.x + (r.w - 20) / 2,
                    r.y + (r.h - 20) / 2,
                    20,
                    color,
                );
                continue;
            }
            _ => continue,
        };
        c.centered(r, label, Font::Caption, color)
    }
    for (i, (at, line)) in g.lines(t).skip(t.scroll).take(g.rows).enumerate() {
        let y = g.log.y + g.log.h - ROW * (i as i32 + 1);
        if let Some((a, z)) = t.selection {
            let start = a.min(z).saturating_sub(at).min(line.len());
            let end = a.max(z).saturating_sub(at).min(line.len());
            if let Some(part) = line.get(start..end)
                && !part.is_empty()
            {
                let x = g.log.x + line[..start].chars().count() as i32 * CELL;
                c.round_rect(
                    Rect::new(x, y, part.chars().count() as i32 * CELL, ROW),
                    2,
                    LAVENDER,
                    70,
                )
            }
        }
        let color = if line.starts_with("! ") {
            RED
        } else if line.starts_with('/') && line.contains(" $ ") {
            MINT
        } else {
            INK
        };
        cells(c, g.log.x, y, line, color)
    }
    let accent = if t.busy() {
        AMBER
    } else if t.code != 0 {
        RED
    } else {
        MINT
    };
    if t.scroll > 0 {
        c.round_rect(Rect::new(b.x + b.w - 7, g.log.y, 3, 28), 1, accent, 200)
    }
    c.round_rect(g.line, 12, PANEL, 255);
    let prompt = if t.busy() { "…" } else { "$" };
    let y = g.line.y + (g.line.h - ROW) / 2;
    let s = t.line.as_str();
    let cursor = s[..t.line.cursor()].chars().count();
    let width = ((g.line.w - 48) / CELL).max(1) as usize;
    let first = (cursor + 1).saturating_sub(width);
    let start = s.char_indices().nth(first).map_or(s.len(), |p| p.0);
    let end = s[start..]
        .char_indices()
        .nth(width)
        .map_or(s.len(), |p| p.0 + start);
    cells(c, g.line.x + 14, y, prompt, accent);
    let x = g.line.x + 36;
    cells(c, x, y, &s[start..end], INK);
    if active && !t.busy() {
        c.round_rect(
            Rect::new(x + (cursor - first) as i32 * CELL, y + 2, 2, ROW - 4),
            1,
            MINT,
            240,
        )
    }
    if s.is_empty() && g.line.w > 200 {
        let r = Rect::new(x + 14, g.line.y, g.line.w - 66, g.line.h);
        centered_fitted(c, r, t.cwd.as_str(), Font::Caption, MUTED)
    }
    c.set_clip(clip)
}
