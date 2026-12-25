//! Trusted input method: bounded presentation state, no application or network
//! access. The focused field alone interprets returned editing commands.
pub mod layout;
mod preview;
use crate::{Phase, Rect};
use preview::ReleasedPreview;
pub use preview::{KeyPreview, PREVIEW_FADE_MS};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Layer {
    Letters,
    Numbers,
    Symbols,
}
/// Field-owned input policy, independent of modal/route identities.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum InputKind {
    #[default]
    Text,
    Digits,
    Hex,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Context {
    pub kind: InputKind,
    pub sensitive: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LetterCase {
    Lower,
    Shift,
    Caps,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Character(char),
    Shift,
    Backspace,
    Layer,
    Space,
    Submit,
    Hide,
    Left,
    Right,
    Clear,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Edit {
    Insert(char),
    Backspace,
    Move(i32),
    Clear,
    Submit,
}
#[derive(Clone, Copy)]
struct Press {
    key: Key,
    rect: Rect,
    x: i32,
    y: i32,
    anchor: i32,
    started: u64,
    repeat_at: u64,
    repeated: bool,
    scrub: bool,
}
#[derive(Clone, Copy)]
pub struct AccentMenu {
    pub base: char,
    pub rect: Rect,
    pub selected: Option<usize>,
}
impl AccentMenu {
    fn selection_at(&self, key: Rect, x: i32, y: i32) -> Option<usize> {
        layout::accent_selection(
            self.rect,
            key,
            layout::accents(self.base).chars().count(),
            x,
            y,
        )
    }
}
pub struct Keyboard {
    context: Context,
    pub(crate) layout: gen_system::locale::KeyboardLayout,
    focused: bool,
    auto_show: bool,
    visible: bool,
    from: i32,
    started: u64,
    until: u64,
    layer: Layer,
    case: LetterCase,
    shift_tapped: Option<u64>,
    press: Option<Press>,
    accents: Option<AccentMenu>,
    released: Option<(Rect, u64)>,
    released_preview: Option<ReleasedPreview>,
    caret_since: u64,
}
const MOTION_MS: u64 = 220;
const HOLD_MS: u64 = 380;
const REPEAT_MS: u64 = 65;
impl Default for Keyboard {
    fn default() -> Self {
        Self::new()
    }
}
impl Keyboard {
    pub fn set_layout(&mut self, layout: gen_system::locale::KeyboardLayout) {
        self.cancel();
        self.layout = layout;
    }
    pub const fn new() -> Self {
        Self {
            context: Context {
                kind: InputKind::Text,
                sensitive: false,
            },
            layout: gen_system::locale::KeyboardLayout::Azerty,
            focused: false,
            auto_show: true,
            visible: false,
            from: 0,
            started: 0,
            until: 0,
            layer: Layer::Letters,
            case: LetterCase::Lower,
            shift_tapped: None,
            press: None,
            accents: None,
            released: None,
            released_preview: None,
            caret_since: 0,
        }
    }
    pub const fn with_auto_show(mut self, enabled: bool) -> Self {
        self.auto_show = enabled;
        self
    }
    pub fn focus(&mut self, now: u64, delay: u64, reduced: bool) {
        self.focus_context(Context::default(), now, delay, reduced);
    }
    pub fn focus_context(&mut self, context: Context, now: u64, delay: u64, reduced: bool) {
        if self.context != context {
            self.cancel();
        }
        self.context = context;
        self.focused = true;
        self.caret_since = now;
        // Security entry must remain operable without a physical keyboard,
        // including setup and a locked desktop. Ordinary PC search stays quiet.
        if self.auto_show || context.sensitive {
            self.show(now.saturating_add(if reduced { 0 } else { delay }), reduced);
        }
    }
    pub fn context(&self) -> Context {
        self.context
    }
    pub fn key_at(&self, index: usize) -> Option<(Key, Rect)> {
        match self.context.kind {
            InputKind::Text => layout::key_layout(index, self.layer, self.layout),
            kind => layout::restricted_key(index, kind),
        }
        .map(|(key, mut rect)| {
            rect.x += layout::PANEL.x;
            (key, rect)
        })
    }
    pub fn set_layer(&mut self, layer: Layer) {
        self.cancel();
        self.layer = layer;
    }
    pub fn blur(&mut self) {
        // Discard field-local interactions without resetting the user's
        // system-wide layout when switching fields, screens or sessions.
        *self = Self {
            layout: self.layout,
            auto_show: self.auto_show,
            ..Self::new()
        };
    }
    pub fn show(&mut self, now: u64, reduced: bool) {
        self.transition(true, now, reduced);
    }
    pub fn hide(&mut self, now: u64, reduced: bool) {
        self.transition(false, now, reduced);
    }
    fn transition(&mut self, visible: bool, now: u64, reduced: bool) {
        self.from = self.progress(now);
        self.visible = visible;
        self.started = now;
        let target = if visible { 1024 } else { 0 };
        self.until = if reduced || self.from == target {
            now
        } else {
            now.saturating_add(MOTION_MS)
        };
        self.cancel();
    }
    pub fn progress(&self, now: u64) -> i32 {
        if !self.focused {
            return 0;
        }
        let target = if self.visible { 1024 } else { 0 };
        if now >= self.until {
            return target;
        }
        let t = now.saturating_sub(self.started).min(MOTION_MS) * 1024 / MOTION_MS;
        let p = 1024 - (1024 - t).pow(3) / (1024 * 1024);
        self.from + (target - self.from) * p as i32 / 1024
    }
    pub fn offset(&self, now: u64) -> i32 {
        layout::PANEL.h * (1024 - self.progress(now)) / 1024
    }
    pub fn visible(&self) -> bool {
        self.focused && self.visible
    }
    pub fn focused(&self) -> bool {
        self.focused
    }
    pub fn layer(&self) -> Layer {
        self.layer
    }
    pub fn letter_case(&self) -> LetterCase {
        self.case
    }
    pub fn character(&self, c: char) -> char {
        if self.case == LetterCase::Lower {
            c
        } else {
            c.to_uppercase().next().unwrap_or(c)
        }
    }
    pub fn interacting(&self) -> bool {
        self.press.is_some()
    }
    pub fn accents(&self) -> Option<AccentMenu> {
        self.accents
    }
    pub fn scrubbing(&self) -> bool {
        self.press.is_some_and(|p| p.scrub)
    }
    pub fn preview(&self, now: u64) -> Option<KeyPreview> {
        if self.context.sensitive {
            return None;
        }
        if let Some(p) = self.press {
            return if self.accents.is_none()
                && p.rect.contains(p.x, p.y)
                && let Key::Character(c) = p.key
            {
                Some(KeyPreview::held(self.character(c), p.rect))
            } else {
                None
            };
        }
        self.released_preview.as_ref()?.sample(now)
    }
    pub fn highlight(&self, rect: Rect, now: u64) -> u8 {
        if self.press.is_some_and(|p| {
            p.rect == rect && (p.rect.contains(p.x, p.y) || p.scrub || self.accents.is_some())
        }) {
            255
        } else if let Some((released, until)) = self.released
            && rect == released
            && now < until
        {
            (until.saturating_sub(now).min(100) * 255 / 100) as u8
        } else {
            0
        }
    }
    pub fn cancel(&mut self) {
        self.press = None;
        self.accents = None;
        self.released = None;
        self.released_preview = None;
    }
    pub fn reset_caret(&mut self, now: u64) {
        self.caret_since = now;
    }
    pub fn caret_visible(&self, now: u64) -> bool {
        let elapsed = now.saturating_sub(self.caret_since);
        self.focused && (elapsed < 900 || ((elapsed - 900) / 500).is_multiple_of(2))
    }
    pub fn moving(&self, now: u64) -> bool {
        self.focused && now < self.until
    }
    pub fn animating(&self, now: u64) -> bool {
        self.moving(now)
            || self.released.is_some_and(|(_, until)| now < until)
            || self
                .released_preview
                .as_ref()
                .is_some_and(|p| p.active(now))
    }
    pub fn needs_frame(&self, now: u64, last: u64) -> bool {
        if !self.focused {
            return false;
        }
        (last < self.until && now >= self.until)
            || self.caret_visible(now) != self.caret_visible(last)
            || self
                .released
                .is_some_and(|(_, until)| last < until && now >= until)
            || self
                .released_preview
                .as_ref()
                .is_some_and(|p| p.final_frame(now, last))
            || self.press.is_some_and(|p| {
                if !p.rect.contains(p.x, p.y) {
                    false
                } else if p.key == Key::Backspace {
                    now >= p.repeat_at
                } else {
                    self.accents.is_none()
                        && !p.scrub
                        && now.saturating_sub(p.started) >= HOLD_MS
                        && (p.key == Key::Space
                            || matches!(p.key, Key::Character(c) if self.context.kind == InputKind::Text && !layout::accents(c).is_empty()))
                }
            })
    }
    /// At most one edit per tick: a delayed frame never catches up with a burst
    /// of deletions. Losing focus/capture cancels every pending repeat.
    pub fn tick(&mut self, now: u64) -> Option<Edit> {
        if self
            .released_preview
            .as_ref()
            .is_some_and(|p| !p.active(now))
        {
            self.released_preview = None;
        }
        if !self.visible() {
            return None;
        }
        let mut p = self.press?;
        if p.key == Key::Backspace && now >= p.repeat_at && p.rect.contains(p.x, p.y) {
            p.repeated = true;
            p.repeat_at = now.saturating_add(REPEAT_MS);
            self.press = Some(p);
            self.caret_since = now;
            return Some(Edit::Backspace);
        }
        if p.rect.contains(p.x, p.y)
            && now.saturating_sub(p.started) >= HOLD_MS
            && self.accents.is_none()
        {
            match p.key {
                Key::Space => {
                    p.scrub = true;
                    self.press = Some(p);
                }
                Key::Character(c)
                    if self.context.kind == InputKind::Text && !layout::accents(c).is_empty() =>
                {
                    let mut menu = AccentMenu {
                        base: c,
                        rect: layout::accent_panel(p.rect, layout::accents(c).chars().count()),
                        selected: None,
                    };
                    menu.selected = menu.selection_at(p.rect, p.x, p.y);
                    self.accents = Some(menu);
                }
                _ => {}
            }
        }
        None
    }
    /// Some means this keyboard owns the event, including canceled/empty hits.
    /// None leaves the pointer to the surrounding search UI or global header.
    pub fn pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
        reduced: bool,
    ) -> Option<Option<Edit>> {
        if phase == Phase::Cancel {
            let captured = self.press.is_some();
            self.cancel();
            return captured.then_some(None);
        }
        let inside = self.progress(now) > 0 && y >= layout::PANEL.y + self.offset(now);
        if self.press.is_none() && !inside {
            return None;
        }
        if !self.visible() || self.moving(now) {
            self.cancel();
            return Some(None);
        }
        match phase {
            Phase::Down => {
                self.cancel();
                if let Some((key, rect)) = layout::hit(self, x, y) {
                    self.press = Some(Press {
                        key,
                        rect,
                        x,
                        y,
                        anchor: x,
                        started: now,
                        repeat_at: now.saturating_add(HOLD_MS),
                        repeated: false,
                        scrub: false,
                    });
                }
            }
            Phase::Move => {
                let Some(mut p) = self.press else {
                    return Some(None);
                };
                p.x = x;
                p.y = y;
                if let Some(menu) = &mut self.accents {
                    menu.selected = menu.selection_at(p.rect, x, y);
                } else if p.key == Key::Space {
                    let steps = (x - p.anchor) / 12;
                    if steps != 0 {
                        p.scrub = true;
                        p.anchor += steps * 12;
                        self.press = Some(p);
                        self.caret_since = now;
                        return Some(Some(Edit::Move(steps.clamp(-32, 32))));
                    }
                } else if matches!(p.key, Key::Character(_))
                    && let Some((key @ Key::Character(_), rect)) = layout::hit(self, x, y)
                    && (key != p.key || rect != p.rect)
                {
                    p.key = key;
                    p.rect = rect;
                    p.started = now;
                }
                self.press = Some(p);
            }
            Phase::Up => {
                let p = self.press.take();
                let menu = self.accents.take();
                let Some(mut p) = p else {
                    return Some(None);
                };
                if let Some(menu) = menu {
                    let Some(index) = menu.selection_at(p.rect, x, y) else {
                        return Some(None);
                    };
                    if let Some(c) = layout::accents(menu.base).chars().nth(index) {
                        return Some(Some(self.insert(c)));
                    }
                    return Some(None);
                }
                // A touch adapter may report the final position only on Up.
                if p.key == Key::Space && (p.scrub || p.rect.contains(x, y)) {
                    let steps = (x - p.anchor) / 12;
                    if steps != 0 {
                        self.caret_since = now;
                        return Some(Some(Edit::Move(steps.clamp(-32, 32))));
                    }
                } else if matches!(p.key, Key::Character(_))
                    && let Some((key @ Key::Character(_), rect)) = layout::hit(self, x, y)
                {
                    p.key = key;
                    p.rect = rect;
                }
                if p.scrub || !p.rect.contains(x, y) {
                    return Some(None);
                }
                self.released = Some((p.rect, now.saturating_add(if reduced { 0 } else { 100 })));
                self.caret_since = now;
                return Some(match p.key {
                    Key::Character(c) => {
                        if !reduced && !self.context.sensitive {
                            // Capture case before insert consumes one-shot Shift.
                            self.released_preview =
                                Some(ReleasedPreview::new(self.character(c), p.rect, now));
                        }
                        Some(self.insert(c))
                    }
                    Key::Space => Some(Edit::Insert(' ')),
                    Key::Backspace if !p.repeated => Some(Edit::Backspace),
                    Key::Left => Some(Edit::Move(-1)),
                    Key::Right => Some(Edit::Move(1)),
                    Key::Clear => Some(Edit::Clear),
                    Key::Submit => Some(Edit::Submit),
                    Key::Hide => {
                        self.hide(now, reduced);
                        None
                    }
                    Key::Layer => {
                        self.layer = if self.layer == Layer::Letters {
                            Layer::Numbers
                        } else {
                            Layer::Letters
                        };
                        None
                    }
                    Key::Shift => {
                        if self.layer != Layer::Letters {
                            self.layer = if self.layer == Layer::Numbers {
                                Layer::Symbols
                            } else {
                                Layer::Numbers
                            };
                        } else {
                            self.case = match self.case {
                                LetterCase::Lower => LetterCase::Shift,
                                LetterCase::Shift
                                    if self
                                        .shift_tapped
                                        .is_some_and(|last| now.saturating_sub(last) <= 320) =>
                                {
                                    LetterCase::Caps
                                }
                                _ => LetterCase::Lower,
                            };
                            self.shift_tapped = Some(now);
                        }
                        None
                    }
                    _ => None,
                });
            }
            Phase::Cancel => {}
        }
        Some(None)
    }
    fn insert(&mut self, c: char) -> Edit {
        let value = self.character(c);
        if c.is_alphabetic() && self.case == LetterCase::Shift {
            self.case = LetterCase::Lower;
        }
        Edit::Insert(value)
    }
}
