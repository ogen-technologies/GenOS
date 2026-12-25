use super::*;
pub(crate) const CELL: i32 = 10;
pub(crate) const ROW: i32 = 22;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Button {
    Tab(usize),
    Add,
    Close,
    Full,
    Escape,
    Complete,
    Ctrl,
    Up,
    Down,
    Left,
    Right,
    Symbol(char),
    Copy,
    Paste,
    Line,
    Log,
}
const KEYS: [Button; 11] = [
    Button::Escape,
    Button::Complete,
    Button::Ctrl,
    Button::Left,
    Button::Right,
    Button::Up,
    Button::Down,
    Button::Symbol('|'),
    Button::Symbol('/'),
    Button::Copy,
    Button::Paste,
];
#[derive(Clone, Copy)]
pub(crate) struct Grid {
    pub bounds: Rect,
    pub log: Rect,
    pub line: Rect,
    pub tools: Rect,
    pub cols: usize,
    pub rows: usize,
}
impl Grid {
    pub fn new(ui: &UiState, now: u64) -> Self {
        let mut b = if ui.terminal_fullscreen() {
            layout::CANVAS
        } else if let Some(area) = ui.desktop_layout(AppId::Terminal) {
            area.content
        } else {
            Rect::new(
                0,
                layout::HEADER_HEIGHT,
                crate::WIDTH as i32,
                crate::HEIGHT as i32 - layout::HEADER_HEIGHT,
            )
        };
        if ui.terminal_focused() && ui.keyboard.progress(now) > 0 {
            b.h =
                b.h.min(crate::keyboard::layout::PANEL.y + ui.keyboard.offset(now) - b.y)
                    .max(0);
        }
        let touch = !layout::desktop::ENABLED || ui.keyboard.visible();
        let tools = Rect::new(
            b.x,
            b.y + b.h - if touch { 42 } else { 0 },
            b.w,
            if touch { 42 } else { 0 },
        );
        let line = Rect::new(b.x + 8, tools.y - 50, b.w - 16, 42);
        let width = (b.w - 28).max(CELL);
        let cols = (width / CELL).clamp(1, 180) as usize;
        let rows = ((line.y - b.y - 56) / ROW)
            .clamp(0, 60)
            .min(6000 / cols as i32) as usize;
        let log = Rect::new(
            b.x + 14,
            line.y - 6 - rows as i32 * ROW,
            cols as i32 * CELL,
            rows as i32 * ROW,
        );
        Self {
            bounds: b,
            log,
            line,
            tools,
            cols,
            rows,
        }
    }
    pub fn buttons(&self, terminal: &Terminal) -> impl Iterator<Item = (Button, Rect)> {
        let b = self.bounds;
        let mut x = b.x + 4;
        let count = terminal.tabs.iter().flatten().count().max(1) as i32;
        let tw = ((b.w - 136) / count).clamp(28, 124);
        let tabs = terminal.tabs.iter().enumerate().filter_map(move |(i, t)| {
            t.as_ref()?;
            let r = Rect::new(x, b.y + 3, tw - 2, 40);
            x += tw;
            Some((Button::Tab(i), r))
        });
        let controls = [Button::Add, Button::Full, Button::Close]
            .into_iter()
            .enumerate()
            .map(move |(i, a)| {
                (
                    a,
                    Rect::new(b.x + b.w - 130 + 42 * i as i32, b.y + 3, 42, 40),
                )
            });
        let bar = self.tools;
        let keys = KEYS
            .into_iter()
            .enumerate()
            .filter(move |_| bar.h != 0)
            .map(move |(i, k)| {
                let x = |n: usize| bar.x + bar.w * n as i32 / KEYS.len() as i32;
                (k, Rect::new(x(i), bar.y, x(i + 1) - x(i), bar.h))
            });
        tabs.chain(controls).chain(keys)
    }
    pub fn hit(&self, t: &Terminal, x: i32, y: i32) -> Option<Button> {
        if !self.bounds.contains(x, y) {
            return None;
        }
        self.buttons(t)
            .find(|(_, r)| r.contains(x, y))
            .map(|p| p.0)
            .or_else(|| {
                if self.line.contains(x, y) {
                    Some(Button::Line)
                } else {
                    Some(Button::Log)
                }
            })
    }
    /// Walk backwards from the last displayed row. Never split a UTF-8 scalar.
    pub fn lines<'a>(&self, t: &'a Tab) -> impl Iterator<Item = (usize, &'a str)> + use<'a> {
        let cols = self.cols;
        let mut start = t.transcript.len();
        let mut rest = "";
        let mut line_end = 0;
        let mut width = cols;
        core::iter::from_fn(move || {
            if rest.is_empty() {
                if start == 0 {
                    return None;
                }
                let mut end = start;
                if t.transcript.as_bytes()[end - 1] == b'\n' {
                    end -= 1
                }
                start = t.transcript[..end].rfind('\n').map_or(0, |p| p + 1);
                rest = &t.transcript[start..end];
                line_end = end;
                if rest.is_empty() {
                    return Some((start, ""));
                }
                // The last visual row holds the remainder, even though we paint bottom-up.
                width = 1 + (rest.chars().count() - 1) % cols;
            }
            let at = rest
                .char_indices()
                .rev()
                .nth(width - 1)
                .map_or(0, |(i, _)| i);
            width = cols;
            let segment = &rest[at..];
            rest = &rest[..at];
            line_end -= segment.len();
            Some((line_end, segment))
        })
    }
    pub fn pos(&self, tab: &Tab, x: i32, y: i32) -> usize {
        let row = (self.log.y + self.log.h - 1 - y).max(0) / ROW;
        let Some((at, line)) = self.lines(tab).nth(row as usize + tab.scroll) else {
            return 0;
        };
        let col = ((x - self.log.x).max(0) / CELL) as usize;
        at + line.char_indices().nth(col).map_or(line.len(), |p| p.0)
    }
}
