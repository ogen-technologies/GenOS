//! One source for key geometry, rendering, accents and touch targets.
use super::{InputKind, Key, Keyboard, Layer};
use crate::Rect;

pub const PANEL: Rect = Rect::new(
    if crate::layout::desktop::ENABLED {
        (crate::WIDTH as i32 - 480) / 2
    } else {
        0
    },
    crate::HEIGHT as i32
        - if crate::layout::desktop::ENABLED {
            380
        } else {
            300
        },
    480,
    300,
);
pub const ROW_Y: i32 = PANEL.y + 50;
pub const ROW_HEIGHT: i32 = 56;
pub const KEY_COUNT: usize = 37;
pub const TOOL_COUNT: usize = 4;
pub const KEY_RADIUS: i32 = 8;
pub const PREVIEW_RADIUS: i32 = 12;
pub const ACCENT_STEP: i32 = 46;
pub const ACCENT_PADDING: i32 = 6;
pub const LETTERS: [&str; 3] = ["azertyuiop", "qsdfghjklm", "wxcvbn"];

/// Public geometry only: the cap stays inside its larger rectangular touch
/// cell. Press feedback never moves either geometry under the user's finger.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Keycap {
    pub bounds: Rect,
    pub radius: i32,
}

pub fn keycap(key: Key, cell: Rect) -> Keycap {
    let toolbar = cell.h < ROW_HEIGHT;
    let height = if toolbar {
        32
    } else if matches!(key, Key::Character(_)) && cell.w >= 64 {
        48
    } else {
        44
    };
    let width = if matches!(key, Key::Character(_)) {
        height.min(cell.w - 2)
    } else {
        cell.w - 6
    };
    Keycap {
        bounds: Rect::new(
            cell.x + (cell.w - width) / 2,
            cell.y + (cell.h - height) / 2,
            width,
            height,
        ),
        radius: if toolbar { 6 } else { KEY_RADIUS },
    }
}

fn tool_cell(index: usize) -> Rect {
    let x = [282, 328, 374, 424][index];
    Rect::new(x, PANEL.y + 4, if index == 3 { 46 } else { 44 }, 44)
}

pub fn restricted_key(index: usize, kind: InputKind) -> Option<(Key, Rect)> {
    let symbols: &[u8] = if kind == InputKind::Hex {
        b"0123456789abcdef"
    } else {
        b"1234567890"
    };
    if let Some(c) = symbols.get(index) {
        let columns = if kind == InputKind::Hex { 4 } else { 3 };
        let width = if columns == 4 { 96 } else { 112 };
        let column = if kind == InputKind::Digits && index == 9 {
            1 // Zero belongs below the middle column of the numeric keypad.
        } else {
            index as i32 % columns
        };
        return Some((
            Key::Character(*c as char),
            Rect::new(
                (480 - columns * width) / 2 + column * width,
                ROW_Y + index as i32 / columns * ROW_HEIGHT,
                width,
                ROW_HEIGHT,
            ),
        ));
    }
    let key = match index {
        33 => Key::Clear,
        34 => Key::Backspace,
        35 => Key::Submit,
        36 => Key::Hide,
        _ => return None,
    };
    Some((key, tool_cell(index - (KEY_COUNT - TOOL_COUNT))))
}
const NUMBERS: [&str; 3] = ["1234567890", "@#€%&-+()/", ".,:;!?"];
const SYMBOLS: [&str; 3] = ["[]{}<>^~*=", "\\_|$£¥•°÷×", "'\"`!?…"];

pub fn key(index: usize, layer: Layer) -> Option<(Key, Rect)> {
    key_layout(index, layer, gen_system::locale::KeyboardLayout::Azerty)
}
pub fn key_layout(
    index: usize,
    layer: Layer,
    layout: gen_system::locale::KeyboardLayout,
) -> Option<(Key, Rect)> {
    let rows = match layer {
        Layer::Letters => layout.rows(),
        Layer::Numbers => NUMBERS,
        Layer::Symbols => SYMBOLS,
    };
    if index < 26 {
        let second = rows[1].chars().count();
        let (row, column) = if index < 10 {
            (0, index)
        } else if index < 10 + second {
            (1, index - 10)
        } else {
            (2, index - 10 - second)
        };
        let count = rows[row].chars().count() as i32;
        let width = 46;
        let left = (480 - count * width) / 2;
        let c = rows[row].chars().nth(column)?;
        return Some((
            Key::Character(c),
            Rect::new(
                left + column as i32 * width,
                ROW_Y + row as i32 * ROW_HEIGHT,
                46,
                ROW_HEIGHT,
            ),
        ));
    }
    Some(match index {
        26 => (Key::Shift, Rect::new(10, PANEL.y + 162, 56, ROW_HEIGHT)),
        27 => (
            Key::Backspace,
            Rect::new(414, PANEL.y + 162, 56, ROW_HEIGHT),
        ),
        28 => (Key::Layer, Rect::new(10, PANEL.y + 224, 64, 56)),
        29 => (Key::Character(','), Rect::new(80, PANEL.y + 224, 46, 56)),
        30 => (Key::Space, Rect::new(134, PANEL.y + 224, 212, 56)),
        31 => (Key::Character('.'), Rect::new(354, PANEL.y + 224, 46, 56)),
        32 => (Key::Submit, Rect::new(410, PANEL.y + 224, 60, 56)),
        33 => (Key::Left, tool_cell(0)),
        34 => (Key::Right, tool_cell(1)),
        35 => (Key::Clear, tool_cell(2)),
        36 => (Key::Hide, tool_cell(3)),
        _ => return None,
    })
}
pub fn hit(keyboard: &Keyboard, x: i32, y: i32) -> Option<(Key, Rect)> {
    (0..KEY_COUNT)
        .filter_map(|i| keyboard.key_at(i))
        .find(|(_, rect)| rect.contains(x, y))
}
pub fn accents(c: char) -> &'static str {
    match c {
        'a' => "aàâ",
        'e' => "eéèêë",
        'i' => "iîï",
        'o' => "oôœ",
        'u' => "uùûü",
        'c' => "cç",
        'y' => "yÿ",
        _ => "",
    }
}
pub fn accent_panel(key: Rect, count: usize) -> Rect {
    let width = count.min(6) as i32 * ACCENT_STEP + 2 * ACCENT_PADDING;
    Rect::new(
        (key.x - 6).clamp(PANEL.x + 8, PANEL.x + 472 - width),
        key.y - 64,
        width,
        58,
    )
}

pub fn accent_cell(panel: Rect, index: usize) -> Rect {
    Rect::new(
        panel.x + ACCENT_PADDING + index as i32 * ACCENT_STEP,
        panel.y + 7,
        44,
        44,
    )
}

/// The base letter remains selected while holding its original key, even if
/// the popover had to shift at an edge. Only a deliberate slide selects an
/// accent; its projected cell is shared with rendering.
pub fn accent_selection(panel: Rect, key: Rect, count: usize, x: i32, y: i32) -> Option<usize> {
    if key.contains(x, y) {
        return Some(0);
    }
    let band = Rect::new(panel.x, panel.y, panel.w, key.y + key.h - panel.y);
    if !band.contains(x, y) {
        return None;
    }
    let index = ((x - panel.x - ACCENT_PADDING).max(0) / ACCENT_STEP) as usize;
    (index < count).then_some(index)
}

pub fn preview(key: Rect) -> Rect {
    const SIZE: i32 = 54;
    Rect::new(
        (key.x + (key.w - SIZE) / 2).clamp(PANEL.x + 8, PANEL.x + 480 - 8 - SIZE),
        key.y - SIZE - 10,
        SIZE,
        SIZE,
    )
}
