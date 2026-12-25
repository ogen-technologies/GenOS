//! One responsive geometry for customization, its preview and all touch targets.
use crate::{Action, Rect};
use gen_desktop::widgets::{Accent, Presentation, Widget};

pub const ACCENTS: [Accent; 3] = [Accent::Mint, Accent::Lavender, Accent::Amber];

#[derive(Clone, Copy)]
pub struct EditorLayout {
    pub panel: Rect,
    pub close: Rect,
    pub preview: Rect,
    pub remove: Rect,
    pub done: Rect,
}
impl EditorLayout {
    pub fn tags(self, stacked: bool) -> Rect {
        Rect::new(40, self.panel.y + 616, if stacked { 232 } else { 400 }, 44)
    }
    pub fn unstack(self) -> Rect {
        Rect::new(284, self.panel.y + 616, 156, 44)
    }
    pub fn new(height: i32, span: u8) -> Self {
        let y = ((height - 680) / 2).max(super::HEADER_HEIGHT + 12);
        let panel = Rect::new(16, y, 448, 680);
        let width = match span {
            1 => 92,
            2 => 192,
            _ => 400,
        };
        Self {
            panel,
            close: Rect::new(396, y + 16, 48, 48),
            preview: Rect::new((480 - width) / 2, y + 100, width, 146),
            remove: Rect::new(40, y + 552, 192, 52),
            done: Rect::new(248, y + 552, 192, 52),
        }
    }
    pub fn choice(self, row: usize, index: usize, count: usize) -> Rect {
        let y = self.panel.y + [298, 384, 470][row];
        let width = (400 - (count as i32 - 1) * 8) / count as i32;
        Rect::new(40 + index as i32 * (width + 8), y, width, 48)
    }
    pub fn hit(self, widget: Widget, x: i32, y: i32) -> Option<Action> {
        if self.close.contains(x, y) || self.done.contains(x, y) {
            return Some(Action::Close);
        }
        if self.tags(widget.stack != 0).contains(x, y) {
            return Some(Action::EditWidgetTags);
        }
        if widget.stack != 0 && self.unstack().contains(x, y) {
            return Some(Action::UnstackWidget);
        }
        if self.remove.contains(x, y) {
            return Some(Action::RemoveWidget);
        }
        for (i, accent) in ACCENTS.into_iter().enumerate() {
            if self.choice(0, i, 3).contains(x, y) {
                return Some(Action::SetWidgetAccent(accent));
            }
        }
        if widget.presentation != Presentation::Text {
            for (i, style) in [Presentation::Metric, Presentation::Gauge]
                .into_iter()
                .enumerate()
            {
                if self.choice(1, i, 2).contains(x, y) {
                    return Some(Action::SetWidgetStyle(style));
                }
            }
        }
        for (i, (span, height)) in [(1, 1), (2, 1), (2, 2), (4, 2)].into_iter().enumerate() {
            if self.choice(2, i, 4).contains(x, y) {
                return Some(Action::SetWidgetSize(span, height));
            }
        }
        None
    }
}

/// A compact local tag page stays above the keyboard in every supported height.
pub struct TagsLayout {
    pub panel: Rect,
    pub heading: Rect,
    pub back: Rect,
    pub input: Rect,
    pub text: Rect,
    pub add: Rect,
    pub error: Rect,
}
impl TagsLayout {
    pub fn new(hand: gen_desktop::Handedness) -> Self {
        let minimum = super::HEADER_HEIGHT + 12;
        let bottom = crate::keyboard::layout::PANEL.y - 12;
        let height = (bottom - minimum).min(416);
        let top = minimum + (bottom - minimum - height) / 2;
        let panel = Rect::new(16, top, 448, height);
        let row = Rect::new(40, top + 12, 400, 44);
        let input = Rect::new(40, top + 174, 400, 48);
        Self {
            panel,
            heading: super::navigation::title(row, hand),
            back: super::navigation::back(row, hand),
            input,
            text: Rect::new(input.x + 16, input.y + 12, 328, 24),
            add: Rect::new(input.x + 352, input.y + 2, 44, 44),
            error: Rect::new(40, top + 226, 400, 32),
        }
    }
    pub fn selected(&self, index: usize, hand: gen_desktop::Handedness) -> Rect {
        let x = 40 + (index % 2) as i32 * 204;
        Rect::new(
            hand.x(x, 196, 480),
            self.panel.y + 72 + (index / 2) as i32 * 48,
            196,
            44,
        )
    }
    pub fn suggestion(&self, index: usize, hand: gen_desktop::Handedness) -> Rect {
        let mut r = self.selected(index, hand);
        r.y += 208;
        r
    }
    pub fn hit(&self, ui: &crate::UiState, x: i32, y: i32) -> Option<Action> {
        if self.back.contains(x, y) {
            return Some(Action::FinishWidgetTags);
        }
        if self.add.contains(x, y) {
            return ui.widget_tag_has_draft().then_some(Action::AddWidgetTag);
        }
        if self.input.contains(x, y) {
            return Some(Action::FocusWidgetTag(x));
        }
        let e = ui.widget_tags_editor()?;
        let w = ui.desktop().widgets().items()[e.slot]?;
        for i in 0..w.tags.len() {
            if self.selected(i, ui.handedness()).contains(x, y) {
                return ui.widget_tag_remove_action(i);
            }
        }
        for i in 0..gen_desktop::widgets::tags::COMPLETIONS {
            if self.suggestion(i, ui.handedness()).contains(x, y) {
                return ui
                    .widget_tag_choice(i, crate::search_layout::TagScope::Editor)
                    .map(|(_, a)| a);
            }
        }
        None
    }
}
