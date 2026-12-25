//! Native, allocation-free Gen-UIX scene builder, usable by any EL0 application.
//! Styling stays semantic; the system renderer owns materials and accessibility.
#![no_std]
#![forbid(unsafe_code)]
pub use gen_app_contract::scene::style::{PhoneStyle, Surface, Symbol, TextStyle, Tone};
pub use gen_app_contract::scene::{Insets, ViewChrome, Visibility};
use gen_app_contract::{AppError, Text, scene::*};
pub mod layout;
pub mod segmented;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Bounds {
    rect: [u16; 4],
    flags: u16,
}
impl Bounds {
    pub const fn new(x: u16, y: u16, w: u16, h: u16) -> Self {
        Self {
            rect: [x, y, w, h],
            flags: 0,
        }
    }
    pub const fn bottom(mut self) -> Self {
        self.flags |= style::BOTTOM;
        self
    }
    pub const fn stretch(mut self) -> Self {
        self.flags |= style::STRETCH;
        self
    }
}
pub struct View<'a> {
    scene: &'a mut AppScene,
    count: usize,
    error: Option<AppError>,
    segment: Option<u8>,
}
impl<'a> View<'a> {
    /// Refers only to an asset in this application's signed GAPP2 resource table.
    pub fn vector(
        &mut self,
        id: u16,
        asset: gen_app_contract::vector::AssetId,
        bounds: Bounds,
        description: &str,
    ) -> &mut Self {
        self.put(Some(id), NodeKind::Vector, bounds, description, asset.get());
        self
    }
    /// Changing generation applies one control exactly once, independently of redraws.
    pub fn animate_vector(
        &mut self,
        node: u16,
        generation: u16,
        control: gen_app_contract::vector::Control,
    ) -> &mut Self {
        if self.segment.is_some() && !self.scene.nodes.iter().flatten().any(|n| n.id == node) {
            return self;
        }
        let existing = self
            .scene
            .animations
            .iter()
            .position(|a| a.is_some_and(|a| a.node == node));
        if let Some(i) = existing.or_else(|| self.scene.animations.iter().position(Option::is_none))
        {
            self.scene.animations[i] = Some(gen_app_contract::vector::Animation {
                node,
                generation,
                control,
            });
        } else {
            self.error = Some(AppError::Capacity);
        }
        self
    }
    pub fn route(&mut self, route: u16, parent: u16, change: NavigationChange) -> &mut Self {
        self.scene.navigation = Navigation {
            route,
            parent,
            change,
        };
        self.scene.chrome.can_go_back = parent != 0;
        self
    }
    /// Local to this view. System overlays always retain their own chrome.
    pub fn system_header(&mut self, visibility: Visibility) -> &mut Self {
        self.scene.chrome.system_header = visibility;
        self
    }
    pub fn titlebar(&mut self, visibility: Visibility) -> &mut Self {
        self.scene.chrome.titlebar = visibility;
        self
    }
    pub fn back_navigation(&mut self, available: bool) -> &mut Self {
        self.scene.chrome.can_go_back = available;
        self
    }
    /// Applied by the OS: never add this top inset to content-local node y.
    pub fn safe_insets(&self) -> Insets {
        self.scene.chrome.safe_insets()
    }
    /// Compose directly into the caller's scene. No intermediate 4 KiB scene
    /// or large Result value is placed on the application's bounded stack.
    pub fn new(scene: &'a mut AppScene, title: &str) -> Self {
        let title = Text::new(title);
        scene.clear();
        scene.title = title.unwrap_or_default();
        Self {
            scene,
            count: 0,
            error: title.err(),
            segment: None,
        }
    }
    /// A responsive app resolves layout before publishing, never during paint.
    pub fn responsive(scene: &'a mut AppScene, title: &str, viewport: ViewportMetrics) -> Self {
        let mut view = Self::new(scene, title);
        if let Err(error) = viewport.validate() {
            view.error = Some(error);
        }
        view.scene.viewport = Some(viewport);
        view
    }
    pub fn content_size(&self) -> (u16, u16) {
        self.scene
            .viewport
            .map_or((VIEWPORT_WIDTH, VIEWPORT_HEIGHT), |v| (v.width, v.height))
    }
    /// Total logical nodes replayed, including nodes outside this segment.
    pub fn node_count(&self) -> usize {
        self.count
    }
    pub fn scroll_window(&mut self, offset: u32, content_height: u32) -> &mut Self {
        self.scene.scroll = Some(ScrollWindow {
            offset,
            content_height,
            window_start: 0,
        });
        self
    }
    pub fn virtual_window(&mut self, window: ScrollWindow) -> &mut Self {
        self.scene.scroll = Some(window);
        self
    }
    fn put(&mut self, id: Option<u16>, kind: NodeKind, bounds: Bounds, text: &str, value: u16) {
        if self.error.is_some() {
            return;
        }
        if self.segment.is_some() && self.count >= gen_app_contract::scene::segmented::NODE_CAPACITY
        {
            self.error = Some(AppError::Capacity);
            return;
        }
        if self
            .segment
            .is_some_and(|s| usize::from(s) != self.count / NODE_CAPACITY)
        {
            self.count += 1;
            return;
        }
        let text = match Text::new(text) {
            Ok(t) => t,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        let local = if self.segment.is_some() {
            self.count % NODE_CAPACITY
        } else {
            self.count
        };
        let Some(slot) = self.scene.nodes.get_mut(local) else {
            self.error = Some(AppError::Capacity);
            return;
        };
        let [x, y, width, height] = bounds.rect;
        *slot = Some(Node {
            id: id.unwrap_or(1000 + self.count as u16),
            kind,
            x,
            y,
            width,
            height,
            text,
            value: value | bounds.flags,
        });
        self.count += 1;
    }
    pub fn surface(&mut self, bounds: Bounds, style: Surface) {
        self.put(None, NodeKind::Surface, bounds, "", style as u16);
    }
    pub fn surface_id(&mut self, id: u16, bounds: Bounds, style: Surface) {
        self.put(Some(id), NodeKind::Surface, bounds, "", style as u16);
    }
    pub fn canvas(&mut self, id: u16, bounds: Bounds, style: Surface) {
        self.put(Some(id), NodeKind::Canvas, bounds, "", style as u16);
    }
    pub fn canvas_continuous(&mut self, id: u16, bounds: Bounds, style: Surface) {
        self.put(
            Some(id),
            NodeKind::Canvas,
            bounds,
            "",
            style as u16 | gen_app_contract::scene::Node::CONTINUOUS_CAPTURE,
        );
    }
    pub fn text_id(&mut self, id: u16, bounds: Bounds, text: &str, style: TextStyle) {
        self.put(Some(id), NodeKind::Text, bounds, text, style as u16);
    }
    pub fn symbol_id(&mut self, id: u16, bounds: Bounds, symbol: Symbol, tone: Tone) {
        self.put(Some(id), NodeKind::Symbol, bounds, "", symbol.styled(tone));
    }
    pub fn text(&mut self, bounds: Bounds, text: &str, style: TextStyle) {
        self.put(None, NodeKind::Text, bounds, text, style as u16);
    }
    pub fn symbol(&mut self, bounds: Bounds, symbol: Symbol, tone: Tone) {
        self.put(None, NodeKind::Symbol, bounds, "", symbol.styled(tone));
    }
    pub fn action(&mut self, id: u16, bounds: Bounds, symbol: Symbol, tone: Tone, label: &str) {
        self.put(
            Some(id),
            NodeKind::Action,
            bounds,
            label,
            symbol.styled(tone),
        );
    }
    pub fn row(&mut self, id: u16, bounds: Bounds, symbol: Symbol, label: &str) {
        self.put(
            Some(id),
            NodeKind::Row,
            bounds,
            label,
            symbol.styled(Tone::Accent),
        );
    }
    pub fn key(&mut self, id: u16, bounds: Bounds, digit: &str) {
        self.put(Some(id), NodeKind::Key, bounds, digit, 0);
    }
    /// Rectangular application command, rendered by the common host material.
    pub fn button(&mut self, id: u16, bounds: Bounds, label: &str) {
        if bounds.rect[2] == bounds.rect[3] {
            self.put(Some(id), NodeKind::Button, bounds, label, 0);
        } else {
            self.put(Some(id), NodeKind::Command, bounds, label, 0);
        }
    }
    /// Per mille (0..=1000), matching the native scene wire and renderer.
    pub fn progress(&mut self, id: u16, bounds: Bounds, per_mille: u16) {
        self.put(Some(id), NodeKind::Progress, bounds, "", per_mille);
    }
    pub fn input(&mut self, id: u16, bounds: Bounds, text: &str) {
        self.put(Some(id), NodeKind::Field, bounds, text, 0);
    }
    pub fn phone(&mut self, id: u16, bounds: Bounds, text: &str) {
        self.phone_styled(id, bounds, text, PhoneStyle::Field);
    }
    pub fn phone_styled(&mut self, id: u16, bounds: Bounds, text: &str, style: PhoneStyle) {
        self.put(Some(id), NodeKind::PhoneInput, bounds, text, style as u16);
    }
    pub fn editor(&mut self, id: u16, bounds: Bounds, text: &str) {
        self.put(Some(id), NodeKind::TextArea, bounds, text, 0);
    }
    pub fn finish(self) -> Result<(), AppError> {
        let result = if self
            .segment
            .is_some_and(|index| index > 0 && self.count <= usize::from(index) * NODE_CAPACITY)
        {
            Err(AppError::Invalid)
        } else {
            self.error.map_or_else(|| self.scene.validate(), Err)
        };
        if result.is_err() {
            // Never leave a partially composed view available to the caller.
            self.scene.clear();
        }
        result
    }
}
