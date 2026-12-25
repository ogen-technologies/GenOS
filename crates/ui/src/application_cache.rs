//! Bounded private text metadata, owned by the active application lifecycle.
//! No pixels or duplicate text; the immutable font atlas needs no revision key.
use crate::{Font, typography};
use alloc::{boxed::Box, vec::Vec};
use gen_app_contract::{
    AppId,
    scene::{AppScene, NODE_CAPACITY, Node, NodeKind},
};
use zeroize::Zeroize;

#[derive(Default, Clone, Copy, Debug)]
pub struct ApplicationStats {
    pub received: u64,
    pub identical: u64,
    pub local: u64,
    pub full: u64,
    pub text_builds: u64,
    pub text_reuses: u64,
}
impl ApplicationStats {
    pub const EMPTY: Self = Self {
        received: 0,
        identical: 0,
        local: 0,
        full: 0,
        text_builds: 0,
        text_reuses: 0,
    };
}

pub(crate) struct Metrics {
    pub font: Font,
    ends: [u8; 97],
    advances: [i32; 97],
    spaces: [bool; 96],
    lines: [u8; 96],
    count: usize,
    line_count: usize,
}
impl Metrics {
    pub fn new(text: &str, font: Font, width: i32) -> Self {
        let mut m = Self {
            font,
            ends: [0; 97],
            advances: [0; 97],
            spaces: [false; 96],
            lines: [0; 96],
            count: 0,
            line_count: 0,
        };
        debug_assert!(text.len() <= 96);
        for (offset, ch) in text.char_indices().take(96) {
            m.spaces[m.count] = ch == ' ';
            let next = m.advances[m.count].saturating_add(typography::glyph(font, ch).5);
            m.count += 1;
            m.ends[m.count] = (offset + ch.len_utf8()) as u8;
            m.advances[m.count] = next;
        }
        let mut start = 0;
        while start < m.len() {
            let end = m.line_end(start, width);
            m.lines[m.line_count] = end as u8;
            m.line_count += 1;
            start = end;
        }
        m
    }
    fn index(&self, offset: usize) -> usize {
        self.ends[..=self.count]
            .partition_point(|b| usize::from(*b) <= offset)
            .saturating_sub(1)
    }
    pub fn len(&self) -> usize {
        usize::from(self.ends[self.count])
    }
    pub fn width(&self, start: usize, end: usize) -> i32 {
        typography::pixels(self.advances[self.index(end)] - self.advances[self.index(start)])
    }
    pub fn prefix(&self, room: i32) -> (usize, i32) {
        if self.count == 0 {
            return (0, 0);
        }
        let i = self.advances[1..=self.count].partition_point(|a| typography::pixels(*a) <= room);
        (
            usize::from(self.ends[i]),
            typography::pixels(self.advances[i]),
        )
    }
    fn line_end(&self, start: usize, width: i32) -> usize {
        let first = self.index(start);
        let mut end = start;
        let mut space = None;
        for i in first..self.count {
            if self.width(start, usize::from(self.ends[i + 1])) > width && end > start {
                return space.unwrap_or(end);
            }
            end = usize::from(self.ends[i + 1]);
            if self.spaces[i] {
                space = Some(end);
            }
        }
        end
    }
    pub fn lines(&self) -> impl Iterator<Item = usize> + '_ {
        self.lines[..self.line_count]
            .iter()
            .map(|n| usize::from(*n))
    }
    pub fn caret(&self, cursor: usize) -> (i32, i32) {
        let cursor = usize::from(self.ends[self.index(cursor)]);
        let mut start = 0;
        for (row, end) in self.lines().enumerate() {
            if cursor < end || end == self.len() {
                return (
                    self.width(start, cursor),
                    row as i32 * (self.font.height() + 8),
                );
            }
            start = end;
        }
        (0, 0)
    }
    pub fn window(&self, cursor: usize, width: i32) -> (usize, usize) {
        let cursor = self.index(cursor);
        let mut start = 0;
        while start < cursor
            && typography::pixels(self.advances[cursor] - self.advances[start]) > width - 8
        {
            start += 1;
        }
        let mut end = cursor;
        while end < self.count
            && typography::pixels(self.advances[end + 1] - self.advances[start]) <= width - 8
        {
            end += 1;
        }
        (usize::from(self.ends[start]), usize::from(self.ends[end]))
    }
}
impl Drop for Metrics {
    fn drop(&mut self) {
        self.ends.zeroize();
        self.advances.zeroize();
        self.spaces.zeroize();
        self.lines.zeroize();
        self.count.zeroize();
        self.line_count.zeroize();
    }
}
struct Entry {
    id: u16,
    metrics: Metrics,
}
#[derive(Default)]
pub(crate) struct TextCache {
    owner: Option<AppId>,
    slots: Option<Box<[Option<Entry>]>>,
}
impl TextCache {
    pub fn retained_bytes(&self) -> usize {
        self.slots
            .as_ref()
            .map_or(0, |s| s.len() * core::mem::size_of::<Option<Entry>>())
    }
    pub fn owns(&self, id: AppId) -> bool {
        self.owner == Some(id)
    }
    pub const fn new() -> Self {
        Self {
            owner: None,
            slots: None,
        }
    }
    pub fn clear(&mut self) {
        self.slots = None;
        self.owner = None;
    }
    pub fn update(
        &mut self,
        owner: AppId,
        scene: &AppScene,
        previous: Option<&AppScene>,
        stats: &mut ApplicationStats,
    ) {
        if self.owner != Some(owner) {
            self.clear();
            self.owner = Some(owner);
        }
        let slots = self.slots.get_or_insert_with(|| {
            (0..NODE_CAPACITY)
                .map(|_| None)
                .collect::<Vec<_>>()
                .into_boxed_slice()
        });
        for (i, node) in scene.nodes.iter().enumerate() {
            let Some(node) = node else {
                slots[i] = None;
                continue;
            };
            if slots[i].as_ref().is_some_and(|e| e.id == node.id)
                && previous
                    .and_then(|p| p.nodes[i].as_ref())
                    .is_some_and(|old| {
                        old.kind == node.kind
                            && old.text == node.text
                            && old.width == node.width
                            && old.value == node.value
                    })
            {
                stats.text_reuses = stats.text_reuses.saturating_add(1);
                continue;
            }
            slots[i] = Self::prepare(node);
            if slots[i].is_some() {
                stats.text_builds = stats.text_builds.saturating_add(1);
            }
        }
    }
    pub fn refresh(&mut self, node: &Node, stats: &mut ApplicationStats) {
        if let Some(slot) = self.slots.as_mut().and_then(|s| {
            s.iter_mut()
                .find(|e| e.as_ref().is_some_and(|e| e.id == node.id))
        }) {
            *slot = Self::prepare(node);
            stats.text_builds = stats.text_builds.saturating_add(1);
        }
    }
    fn prepare(node: &Node) -> Option<Entry> {
        let mut font = match node.kind {
            NodeKind::Text => match node.style_value() {
                0 => Font::Title,
                1 | 4 | 7 => Font::Small,
                3 | 8 => Font::Caption,
                6 => Font::Hero,
                _ => Font::Body,
            },
            NodeKind::Row | NodeKind::Command => Font::Label,
            NodeKind::Key => Font::Heading,
            NodeKind::Button | NodeKind::Label => Font::Title,
            kind if kind.input() => Font::Body,
            _ => return None,
        };
        let width = (i32::from(node.width) - 36).max(1);
        if node.kind == NodeKind::PhoneInput
            && node.style_value() == 1
            && typography::width(node.text.as_str(), Font::Heading) <= i32::from(node.width) - 44
        {
            font = Font::Heading;
        }
        Some(Entry {
            id: node.id,
            metrics: Metrics::new(node.text.as_str(), font, width),
        })
    }
    pub fn get(&self, id: u16) -> Option<&Metrics> {
        self.slots
            .as_ref()?
            .iter()
            .flatten()
            .find(|e| e.id == id)
            .map(|e| &e.metrics)
    }
}
const _: () = assert!(
    core::mem::size_of::<Option<Entry>>() * NODE_CAPACITY + core::mem::size_of::<TextCache>()
        <= 32 * 1024
);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metrics_preserve_fractional_rounding_utf8_wrapping_and_caret_windows() {
        for text in [
            "",
            "é",
            "a b  c defghij",
            "été façade 東京 🦀 texte prolongé",
            "iiiiMMMMWW espace",
        ] {
            for font in [
                Font::Body,
                Font::Heading,
                Font::Small,
                Font::Title,
                Font::Hero,
            ] {
                for width in [0, 1, 17, 44, 90, 240, 432] {
                    let m = Metrics::new(text, font, width);
                    assert_eq!(m.width(0, text.len()), typography::width(text, font));
                    let (prefix, advance) = typography::fitting_prefix(text, font, width);
                    assert_eq!(m.prefix(width), (prefix.len(), advance));
                    let mut start = 0;
                    for end in m.lines() {
                        assert_eq!(
                            end,
                            start
                                + crate::layout::application::line_end(&text[start..], width, font)
                        );
                        start = end;
                    }
                    assert_eq!(start, text.len());
                    let mut buffer = gen_desktop::text::TextBuffer::<96>::new();
                    for ch in text.chars() {
                        buffer.insert(ch);
                    }
                    for _ in 0..=text.chars().count() {
                        assert_eq!(
                            m.window(buffer.cursor(), width),
                            crate::layout::text_window_font(&buffer, width, font)
                        );
                        if font == Font::Body {
                            assert_eq!(
                                m.caret(buffer.cursor()),
                                crate::layout::application::caret(text, buffer.cursor(), width)
                            );
                        }
                        buffer.move_cursor(-1);
                    }
                }
            }
        }
    }
    #[test]
    fn private_metadata_has_a_fixed_budget_and_is_erased_on_release() {
        extern crate std;
        std::println!(
            "APPLICATION_MEMORY text={} renderer={} prepared={}",
            core::mem::size_of::<Option<Entry>>() * NODE_CAPACITY
                + core::mem::size_of::<TextCache>(),
            core::mem::size_of::<crate::gpu_scene::SceneRenderer>(),
            core::mem::size_of::<crate::gpu_scene::PreparedScene>()
        );
        let mut cache = TextCache::new();
        let mut scene = AppScene::default();
        scene.nodes[0] = Some(Node {
            id: 1,
            kind: NodeKind::TextArea,
            x: 0,
            y: 0,
            width: 300,
            height: 200,
            text: gen_app_contract::Text::literal("private"),
            value: 0,
        });
        let mut stats = ApplicationStats::EMPTY;
        cache.update(AppId::Notes, &scene, None, &mut stats);
        cache.update(AppId::Notes, &scene, Some(&scene), &mut stats);
        assert_eq!((stats.text_builds, stats.text_reuses), (1, 1));
        assert!(cache.get(1).is_some());
        cache.clear();
        assert!(cache.slots.is_none() && cache.owner.is_none());
        assert!(
            core::mem::size_of::<Option<Entry>>() * NODE_CAPACITY
                + core::mem::size_of::<TextCache>()
                <= 32768
        );
    }
}
