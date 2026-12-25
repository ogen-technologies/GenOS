//! Declarative application viewport; system chrome and permission prompts are separate.
use crate::{AppError, Text};
pub mod segmented;
pub mod style;
pub mod viewport;
pub use viewport::{Insets, ViewChrome, ViewportMetrics, Visibility};
mod wire;
pub use wire::EVENT_BYTES;
pub const NODE_CAPACITY: usize = 32;
pub const SCENE_BYTES: usize = 4096;
pub const VIEWPORT_WIDTH: u16 = 480;
pub const VIEWPORT_HEIGHT: u16 = 640;
/// A virtualized window publishes only visible nodes. Logical content extent
/// is bounded independently from the fixed 32-node scene and 4 KiB wire.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScrollWindow {
    pub offset: u32,
    pub content_height: u32,
    pub window_start: u32,
}
impl ScrollWindow {
    pub fn maximum(self, height: u16) -> u32 {
        self.content_height.saturating_sub(u32::from(height))
    }
    pub fn validate(self, height: u16) -> Result<(), AppError> {
        if self.content_height > i32::MAX as u32
            || self.offset > self.maximum(height)
            || self.window_start > self.offset
        {
            Err(AppError::Invalid)
        } else {
            Ok(())
        }
    }
}
/// Host-side invalidation only; does not alter the scene wire format.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SceneDiff {
    Identical,
    Content { nodes: u32 },
    Structure,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum NodeKind {
    Label = 0,
    Button = 1,
    TextInput = 2,
    Progress = 3,
    Surface = 4,
    Text = 5,
    Symbol = 6,
    Action = 7,
    Row = 8,
    TextArea = 9,
    Key = 10,
    PhoneInput = 11,
    Field = 12,
    Vector = 13,
    Canvas = 14,
    Command = 15,
}
impl NodeKind {
    pub const fn input(self) -> bool {
        matches!(
            self,
            Self::TextInput | Self::TextArea | Self::PhoneInput | Self::Field
        )
    }
    pub const fn circular(self) -> bool {
        matches!(self, Self::Button | Self::Action | Self::Key)
    }
    pub const fn extended(self) -> bool {
        self as u8 >= 4
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Node {
    pub id: u16,
    pub kind: NodeKind,
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub text: Text<96>,
    pub value: u16,
}
impl Node {
    /// ABI6 Canvas-only opt-in. Publication generations may advance during a
    /// pose; the application still validates its pinned document revision.
    pub const CONTINUOUS_CAPTURE: u16 = 4;
    pub fn continuous_capture(&self) -> bool {
        self.kind == NodeKind::Canvas && self.value & Self::CONTINUOUS_CAPTURE != 0
    }
    pub fn bottom_anchored(&self) -> bool {
        self.kind.extended() && self.value & style::BOTTOM != 0
    }
    pub fn stretches(&self) -> bool {
        self.kind.extended() && self.value & style::STRETCH != 0
    }
    pub fn style_value(&self) -> u16 {
        let value = self.value & style::CONTENT;
        if self.kind == NodeKind::Canvas {
            value & !Self::CONTINUOUS_CAPTURE
        } else {
            value
        }
    }
    fn validate_style(&self) -> bool {
        if !self.kind.extended() {
            return true;
        }
        if self.stretches()
            && (!matches!(self.kind, NodeKind::Surface | NodeKind::TextArea)
                || self.bottom_anchored())
        {
            return false;
        }
        let v = self.style_value();
        match self.kind {
            NodeKind::Surface | NodeKind::Canvas => v <= 2,
            NodeKind::Text => v <= 9,
            NodeKind::Symbol | NodeKind::Action | NodeKind::Row => {
                v >> 8 <= 2 && style::Symbol::from_raw(v & 255).is_ok()
            }
            NodeKind::TextArea | NodeKind::Key | NodeKind::Field | NodeKind::Command => v == 0,
            NodeKind::Vector => {
                crate::vector::AssetId::new(v).is_ok()
                    && self.width <= 256
                    && self.height <= 128
                    && u32::from(self.width) * u32::from(self.height) <= 128 * 1024
            }
            NodeKind::PhoneInput => {
                v <= style::PhoneStyle::Display as u16
                    && self.text.as_str().len() <= 32
                    && self
                        .text
                        .as_str()
                        .bytes()
                        .all(|b| b.is_ascii_digit() || b"+*# ()-".contains(&b))
            }
            _ => false,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AppScene {
    pub viewport: Option<ViewportMetrics>,
    pub scroll: Option<ScrollWindow>,
    pub navigation: Navigation,
    pub chrome: ViewChrome,
    pub title: Text<48>,
    pub nodes: [Option<Node>; NODE_CAPACITY],
    pub animations: [Option<crate::vector::Animation>; crate::vector::ANIMATION_CAPACITY],
}
impl Default for AppScene {
    fn default() -> Self {
        Self {
            viewport: None,
            scroll: None,
            navigation: Navigation::default(),
            chrome: ViewChrome::default(),
            title: Text::EMPTY,
            nodes: [None; NODE_CAPACITY],
            animations: [None; crate::vector::ANIMATION_CAPACITY],
        }
    }
}
impl AppScene {
    /// Compare validated scenes in painter order. A changed identity, geometry,
    /// route or animation control requires the conservative composition path.
    pub fn difference(&self, previous: &Self) -> SceneDiff {
        if self.viewport != previous.viewport
            || self.scroll != previous.scroll
            || self.navigation != previous.navigation
            || self.chrome != previous.chrome
            || self.title != previous.title
            || self.animations != previous.animations
        {
            return SceneDiff::Structure;
        }
        let mut nodes = 0u32;
        for (i, (new, old)) in self.nodes.iter().zip(&previous.nodes).enumerate() {
            match (new, old) {
                (None, None) => {}
                (Some(a), Some(b))
                    if a.id == b.id
                        && a.kind == b.kind
                        && (a.x, a.y, a.width, a.height) == (b.x, b.y, b.width, b.height)
                        && a.bottom_anchored() == b.bottom_anchored()
                        && a.stretches() == b.stretches() =>
                {
                    if a != b {
                        nodes |= 1 << i;
                    }
                }
                _ => return SceneDiff::Structure,
            }
        }
        if nodes == 0 {
            SceneDiff::Identical
        } else {
            SceneDiff::Content { nodes }
        }
    }
    pub fn clear(&mut self) {
        use zeroize::Zeroize;
        self.title.clear();
        self.viewport = None;
        self.scroll = None;
        self.navigation = Navigation::default();
        self.chrome = ViewChrome::default();
        for node in self.nodes.iter_mut().flatten() {
            node.text.clear();
            node.value.zeroize();
        }
        self.nodes.fill(None);
        self.animations.fill(None);
    }
    pub fn validate(&self) -> Result<(), AppError> {
        if self.viewport.is_none()
            && self
                .nodes
                .iter()
                .flatten()
                .any(|n| matches!(n.kind, NodeKind::Canvas | NodeKind::Command))
        {
            return Err(AppError::Invalid);
        }
        if let Some(viewport) = self.viewport {
            viewport.validate()?;
        }
        if let Some(scroll) = self.scroll {
            let viewport = self.viewport.ok_or(AppError::Invalid)?;
            scroll.validate(viewport.height)?;
        }
        let (width, mut height) = self
            .viewport
            .map_or((VIEWPORT_WIDTH, VIEWPORT_HEIGHT), |v| (v.width, v.height));
        if let Some(s) = self.scroll {
            height = s
                .content_height
                .saturating_sub(s.window_start)
                .min(u32::from(u16::MAX)) as u16;
        }
        if (self.navigation.route == 0 && self.navigation != Navigation::default())
            || (self.navigation.route != 0
                && (self.navigation.route == self.navigation.parent
                    || self.chrome.can_go_back != (self.navigation.parent != 0)))
        {
            return Err(AppError::Invalid);
        }
        let mut ended = false;
        for (i, node) in self.nodes.iter().enumerate() {
            if let Some(n) = node {
                if ended
                    || n.id == 0
                    || n.width == 0
                    || n.height == 0
                    || n.x as u32 + n.width as u32 > u32::from(width)
                    || n.y as u32 + n.height as u32 > u32::from(height)
                    || self.nodes[..i]
                        .iter()
                        .flatten()
                        .any(|prior| prior.id == n.id)
                    || (n.kind == NodeKind::Progress && n.value > 1000)
                    || (n.kind.circular() && n.width != n.height)
                    || !n.validate_style()
                    || (matches!(
                        n.kind,
                        NodeKind::Action
                            | NodeKind::Key
                            | NodeKind::Row
                            | NodeKind::Field
                            | NodeKind::TextArea
                            | NodeKind::PhoneInput
                            | NodeKind::Canvas
                            | NodeKind::Command
                    ) && (n.width < 44 || n.height < 44))
                {
                    return Err(AppError::Invalid);
                }
            } else {
                ended = true;
            }
        }
        // Shared shelf layout is deterministic; reject overload rather than resize.
        let (mut x, mut y, mut row) = (0u32, 0u32, 0u32);
        for n in self
            .nodes
            .iter()
            .flatten()
            .filter(|n| n.kind == NodeKind::Vector)
        {
            let (w, h) = (u32::from(n.width), u32::from(n.height));
            if x + w > 256 {
                x = 0;
                y += row;
                row = 0;
            }
            if y + h > 128 {
                return Err(AppError::Capacity);
            }
            x += w;
            row = row.max(h);
        }
        let mut ended = false;
        for (i, entry) in self.animations.iter().enumerate() {
            if let Some(a) = entry {
                if ended
                    || a.generation == 0
                    || !self
                        .nodes
                        .iter()
                        .flatten()
                        .any(|n| n.id == a.node && n.kind == NodeKind::Vector)
                    || self.animations[..i]
                        .iter()
                        .flatten()
                        .any(|p| p.node == a.node)
                    || matches!(a.control,crate::vector::Control::Seek(t) if t>86_400_000)
                {
                    return Err(AppError::Invalid);
                }
            } else {
                ended = true;
            }
        }
        Ok(())
    }
}
/// Stable route identity; content refreshes use Keep, never a synthetic push.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Navigation {
    pub route: u16,
    pub parent: u16,
    pub change: NavigationChange,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u8)]
pub enum NavigationChange {
    #[default]
    Keep,
    Push,
    Replace,
    Pop,
    Reset,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppEvent {
    Pointer(segmented::PointerSample),
    ViewportChanged(ViewportMetrics),
    ScrollWindow(u32),
    Start,
    Resume,
    Suspend,
    Stop,
    Activate(u16),
    TextChanged(u16, Text<96>),
    ServiceReady(u32),
    Back,
    Invoke(crate::actions::Invocation),
    ActionResult(crate::actions::Completion),
}
impl AppEvent {
    pub fn clear(&mut self) {
        match self {
            Self::TextChanged(_, text) => text.clear(),
            Self::Invoke(invocation) => invocation.clear(),
            Self::ActionResult(value) => value.clear(),
            _ => {}
        }
        *self = Self::Stop;
    }
}
