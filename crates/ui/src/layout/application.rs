//! Shared native app geometry for drawing, touch and keyboard avoidance.
use crate::{Font, Rect, typography};
use gen_app_contract::scene::{Insets, Node, VIEWPORT_HEIGHT, VIEWPORT_WIDTH, ViewChrome};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AppLayout {
    pub insets: Insets,
    pub content: Rect,
    pub titlebar: Option<Rect>,
    viewport_height: u16,
}
impl AppLayout {
    /// Actual immersive content slot, before a responsive application chooses
    /// a smaller admitted viewport. Chrome is outside application coordinates.
    pub fn host_immersive(chrome: ViewChrome) -> Self {
        let top = if chrome.system_header == gen_app_contract::scene::Visibility::Visible {
            super::HEADER_HEIGHT
        } else {
            0
        };
        let title = i32::from(chrome.titlebar_height());
        let bottom = i32::from(chrome.safe_insets().bottom);
        let mut area = Self::in_content(Rect::new(
            0,
            top + title,
            crate::WIDTH as i32,
            (crate::HEIGHT as i32 - top - title - bottom).max(0),
        ));
        area.titlebar = (title > 0).then_some(Rect::new(0, top, crate::WIDTH as i32, title));
        area
    }
    pub fn immersive(scene: Option<&gen_app_contract::scene::AppScene>) -> Self {
        let chrome = scene.map_or_else(ViewChrome::default, |s| s.chrome);
        let Some(viewport) = scene.and_then(|s| s.viewport) else {
            return Self::new(crate::HEIGHT as i32, chrome);
        };
        let host = Self::host_immersive(chrome);
        let mut area = Self::responsive(host.content, viewport);
        area.titlebar = host.titlebar;
        area
    }
    /// Host-owned content slot; the scene keeps its logical node and font sizes.
    pub fn in_content(content: Rect) -> Self {
        let inset = |value: i32| value.clamp(0, i32::from(u16::MAX)) as u16;
        Self {
            insets: Insets {
                top: inset(content.y),
                right: inset(
                    (crate::WIDTH as i32).saturating_sub(content.x.saturating_add(content.w)),
                ),
                bottom: inset(
                    (crate::HEIGHT as i32).saturating_sub(content.y.saturating_add(content.h)),
                ),
                left: inset(content.x),
            },
            content,
            titlebar: None,
            viewport_height: VIEWPORT_HEIGHT,
        }
    }
    /// Reflow declarative node rectangles to a narrower host slot. Fonts and
    /// vector assets retain their native quality; no bitmap resampling is used.
    pub fn in_window(content: Rect) -> Self {
        let mut area = Self::in_content(content);
        if area.content.w > i32::from(VIEWPORT_WIDTH) {
            area.content.x += (area.content.w - i32::from(VIEWPORT_WIDTH)) / 2;
            area.content.w = i32::from(VIEWPORT_WIDTH);
        }
        area
    }
    pub fn responsive(content: Rect, viewport: gen_app_contract::scene::ViewportMetrics) -> Self {
        let mut area = Self::in_content(content);
        area.viewport_height = viewport.height;
        if area.content.w > i32::from(viewport.width) {
            area.content.x += (area.content.w - i32::from(viewport.width)) / 2;
            area.content.w = i32::from(viewport.width);
        }
        area.content.h = area.content.h.min(i32::from(viewport.height));
        area
    }
    pub fn new(screen_height: i32, chrome: ViewChrome) -> Self {
        let insets = chrome.safe_insets();
        let top = i32::from(chrome.content_top());
        let width = i32::from(VIEWPORT_WIDTH);
        Self {
            insets,
            content: Rect::new(
                0,
                top,
                width,
                (screen_height - top - i32::from(insets.bottom)).max(0),
            ),
            titlebar: (chrome.titlebar_height() > 0).then_some(Rect::new(
                0,
                i32::from(insets.top),
                width,
                i32::from(chrome.titlebar_height()),
            )),
            viewport_height: VIEWPORT_HEIGHT,
        }
    }
    pub fn close(self, hand: gen_desktop::Handedness) -> Option<Rect> {
        self.titlebar.map(|bar| {
            super::navigation::back(
                Rect::new(
                    bar.x + 24,
                    bar.y + 4,
                    (bar.w - 48).max(0),
                    (bar.h - 8).clamp(24, 44),
                ),
                hand,
            )
        })
    }
    pub fn rect(self, node: &Node, offset: i32) -> Rect {
        // A smaller host slot moves bottom anchors upward without shrinking
        // controls or text. Stretch surfaces alone absorb the signed delta.
        let extra = self.content.h - i32::from(self.viewport_height);
        let width = i32::from(node.width);
        Rect::new(
            self.content.x + i32::from(node.x),
            self.content.y
                + (i32::from(node.y) + if node.bottom_anchored() { extra } else { 0 }).max(0)
                + offset,
            width,
            (i32::from(node.height) + if node.stretches() { extra } else { 0 }).max(0),
        )
    }
}
/// One hit path for the ordinary window and a host-provided application slot.
pub(crate) fn hit(
    ui: &crate::UiState,
    id: gen_app_contract::AppId,
    x: i32,
    y: i32,
    now: u64,
) -> Option<crate::Action> {
    let area = ui.application_layout();
    if area
        .close(ui.handedness())
        .is_some_and(|back| back.contains(x, y))
    {
        return Some(crate::Action::Close);
    }
    if !area.content.contains(x, y) || y >= ui.application_bottom(now) {
        return None;
    }
    let offset = ui.application_offset(now);
    for node in ui.scene_nodes(id, ui.app_scene.as_ref()?).rev() {
        let rect = area.rect(node, offset);
        match node.kind {
            kind if kind.circular() && super::circle_hit(rect, x, y) => {
                return Some(crate::Action::AppEvent(
                    id,
                    gen_app_contract::scene::AppEvent::Activate(node.id),
                ));
            }
            kind if kind.input() && rect.contains(x, y) => {
                return Some(crate::Action::FocusApplication(node.id));
            }
            gen_app_contract::scene::NodeKind::Row
            | gen_app_contract::scene::NodeKind::Canvas
            | gen_app_contract::scene::NodeKind::Command
                if rect.contains(x, y) =>
            {
                return Some(crate::Action::AppEvent(
                    id,
                    gen_app_contract::scene::AppEvent::Activate(node.id),
                ));
            }
            _ => {}
        }
    }
    None
}
/// UTF-8-safe soft wrapping; every iteration consumes at least one character.
pub fn line_end(text: &str, width: i32, font: Font) -> usize {
    let mut end = 0;
    let mut space = None;
    let mut advance = 0i32;
    for (i, ch) in text.char_indices() {
        let next = i + ch.len_utf8();
        advance = advance.saturating_add(typography::glyph(font, ch).5);
        if advance.saturating_add(63) / 64 > width && end > 0 {
            return space.unwrap_or(end);
        }
        end = next;
        if ch == ' ' {
            space = Some(end);
        }
    }
    end
}
pub fn caret(text: &str, cursor: usize, width: i32) -> (i32, i32) {
    let mut start = 0;
    let mut row = 0;
    let mut cursor = cursor.min(text.len());
    while !text.is_char_boundary(cursor) {
        cursor -= 1;
    }
    while start < text.len() {
        let end = start + line_end(&text[start..], width, Font::Body);
        if cursor < end || end == text.len() {
            return (
                typography::width(&text[start..cursor], Font::Body),
                row * (Font::Body.height() + 8),
            );
        }
        start = end;
        row += 1;
    }
    (0, 0)
}
