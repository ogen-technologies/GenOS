//! Signed, immutable application geometry and one private, bounded pixel owner.
//! Preparation is called by the scheduler, never by Canvas or input handling.
use crate::{Canvas, DeviceScreen, Rect, UiState};
use alloc::{boxed::Box, sync::Arc, vec::Vec};
use gen_app_contract::{
    AppId,
    scene::{AppScene, Node, NodeKind},
    vector::{Assets, Control},
};
use gen_vector::{
    animation::{Clock, Control as Playback},
    atlas::{Atlas, HEIGHT, Instance, Rect as Tile, WIDTH},
};
#[derive(Default)]
pub(crate) struct View {
    owner: Option<AppId>,
    pub(crate) changed: bool,
    assets: Option<Assets>,
    atlas: Option<Box<Atlas>>,
}
impl View {
    pub fn retained_bytes(&self) -> usize {
        self.atlas.as_ref().map_or(0, |a| a.retained_bytes())
    }
    pub fn owns(&self, id: AppId) -> bool {
        self.owner == Some(id)
    }
    pub const fn new() -> Self {
        Self {
            owner: None,
            changed: false,
            assets: None,
            atlas: None,
        }
    }
    fn load(&mut self, id: AppId, assets: Option<Assets>) -> bool {
        let same = self.owner == Some(id)
            && match (&self.assets, &assets) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
        if !same {
            self.clear();
            self.owner = Some(id);
            self.assets = assets;
        }
        !same
    }
    fn valid(assets: Option<&Assets>, scene: &AppScene) -> bool {
        Self::valid_nodes(assets, scene.nodes.iter().flatten())
    }
    fn valid_set(
        assets: Option<&Assets>,
        scene: &gen_app_contract::scene::segmented::SceneSet,
    ) -> bool {
        Self::valid_nodes(assets, scene.nodes())
    }
    fn valid_nodes<'a>(
        assets: Option<&Assets>,
        nodes: impl Iterator<Item = &'a Node> + Clone,
    ) -> bool {
        nodes
            .clone()
            .filter(|n| n.kind == NodeKind::Vector)
            .all(|n| assets.is_some_and(|a| a.iter().any(|a| a.id.get() == n.style_value())))
            && nodes
                .filter(|n| n.kind == NodeKind::Vector)
                .filter(|n| {
                    assets.is_some_and(|a| {
                        a.iter().any(|a| {
                            a.id.get() == n.style_value() && a.resource.document().animated()
                        })
                    })
                })
                .count()
                <= gen_vector::animation::INSTANCE_LIMIT
    }

    pub fn scene(&mut self, id: AppId, scene: &AppScene, now: u64, reduced: bool) {
        self.configure(
            id,
            scene.nodes.iter().flatten(),
            scene.animations.iter().flatten(),
            now,
            reduced,
        );
    }
    pub fn scene_set(
        &mut self,
        id: AppId,
        scene: &gen_app_contract::scene::segmented::SceneSet,
        now: u64,
        reduced: bool,
    ) {
        self.configure(id, scene.nodes(), scene.animations(), now, reduced);
    }
    fn configure<'a>(
        &mut self,
        id: AppId,
        nodes: impl Iterator<Item = &'a Node> + Clone,
        animations: impl Iterator<Item = &'a gen_app_contract::vector::Animation> + Clone,
        now: u64,
        reduced: bool,
    ) {
        if self.owner != Some(id) {
            return;
        }
        let Some(assets) = self.assets.as_ref() else {
            return;
        };
        if !nodes.clone().any(|n| n.kind == NodeKind::Vector) {
            if let Some(a) = self.atlas.as_mut() {
                a.clear();
            }
            return;
        }
        let atlas = self.atlas.get_or_insert_with(|| Box::new(Atlas::new()));
        let mut entries = Vec::with_capacity(gen_vector::atlas::INSTANCES);
        let (mut x, mut y, mut row) = (0usize, 0usize, 0usize);
        for node in nodes.filter(|n| n.kind == NodeKind::Vector) {
            let Some(asset) = assets.iter().find(|a| a.id.get() == node.style_value()) else {
                return;
            };
            let (w, h) = (usize::from(node.width), usize::from(node.height));
            if x + w > WIDTH {
                x = 0;
                y += row;
                row = 0;
            }
            if w > WIDTH || y + h > HEIGHT {
                return;
            }
            let previous = atlas
                .instances()
                .iter()
                .find(|e| e.node == node.id && Arc::ptr_eq(&e.resource, &asset.resource));
            let mut clock = previous.map_or_else(Clock::default, |p| p.clock);
            if previous.is_none() {
                clock.control(Playback::Play, now);
            }
            let mut generation = previous.map_or(0, |p| p.generation);
            if let Some(a) = animations.clone().find(|a| a.node == node.id)
                && a.generation != generation
            {
                generation = a.generation;
                clock.control(
                    match a.control {
                        Control::Play => Playback::Play,
                        Control::Pause => Playback::Pause,
                        Control::Resume => Playback::Resume,
                        Control::Stop => Playback::Stop,
                        Control::Seek(t) => Playback::Seek(t),
                    },
                    now,
                );
            }
            entries.push(Instance {
                node: node.id,
                resource: asset.resource.clone(),
                rect: Tile {
                    x: x as u16,
                    y: y as u16,
                    width: w as u16,
                    height: h as u16,
                },
                clock,
                generation,
            });
            x += w;
            row = row.max(h);
        }
        let _ = atlas.configure(entries, now, 0xffffffff, reduced);
    }
    pub fn clear(&mut self) {
        if let Some(a) = self.atlas.as_mut() {
            a.clear();
        }
        self.changed = false;
        self.assets = None;
        self.owner = None;
    }
    pub fn draw(
        &self,
        c: &mut Canvas<'_>,
        id: AppId,
        node: &Node,
        r: Rect,
        image: gen_graphics::ImageId,
    ) {
        if self.owner != Some(id) {
            return;
        }
        let (Some(atlas), Some(assets)) = (&self.atlas, &self.assets) else {
            return;
        };
        let Some(asset) = assets.iter().find(|a| a.id.get() == node.style_value()) else {
            return;
        };
        let Some(tile) = atlas.published().iter().find(|p| {
            p.node == node.id
                && Arc::ptr_eq(&p.resource, &asset.resource)
                && i32::from(p.rect.width) == r.w
                && i32::from(p.rect.height) == r.h
        }) else {
            return;
        };
        c.vector_pixels(r, atlas.pixels(), tile.rect, image);
    }
}
impl UiState {
    pub fn retained_presentation_bytes(&self) -> usize {
        self.retained_presentation_owned_bytes() + gen_vector::resource::Resource::allocated_bytes()
    }
    pub fn presentation_reservation_required(&self) -> usize {
        self.retained_presentation_owned_bytes() + gen_vector::cache::GEOMETRY_BYTES
    }
    fn retained_presentation_owned_bytes(&self) -> usize {
        core::mem::size_of::<Self>()
            + core::mem::size_of_val(&*self.workspace)
            + self.app_text.retained_bytes()
            + self.vectors.retained_bytes()
            + self.native_routes.retained_bytes()
            + self.retained_scene_set_bytes()
            + self
                .workspace
                .presentations()
                .map(|p| {
                    core::mem::size_of_val(&*p.scene)
                        + p.resources.as_ref().map_or(0, |resources| {
                            core::mem::size_of_val(&**resources)
                                + resources.text.retained_bytes()
                                + resources.vectors.retained_bytes()
                        })
                })
                .sum::<usize>()
    }
    pub(crate) fn presentation_vectors(&self, id: AppId) -> &View {
        if self.vectors.owns(id) {
            &self.vectors
        } else {
            self.workspace
                .presentation(id)
                .and_then(|p| p.resources.as_ref())
                .map_or(&self.vectors, |resources| &resources.vectors)
        }
    }
    pub(crate) fn presentation_text(&self, id: AppId) -> &crate::application_cache::TextCache {
        if self.app_text.owns(id) {
            &self.app_text
        } else {
            self.workspace
                .presentation(id)
                .and_then(|p| p.resources.as_ref())
                .map_or(&self.app_text, |resources| &resources.text)
        }
    }
    pub(crate) fn presentation_vector_image(&self, id: AppId) -> gen_graphics::ImageId {
        self.desktop_windows
            .owner
            .get(id)
            .filter(|_| self.window_mode() == gen_desktop::windows::Mode::Windowed)
            .map_or(gen_graphics::ImageId::VECTOR, |w| {
                gen_graphics::ImageId(gen_graphics::ImageId::PRESENTATION_BASE + u16::from(w.slot))
            })
    }
    /// All published desktop atlases, stable slot IDs independent of z order.
    pub fn presentation_vector_pixels(
        &self,
    ) -> impl Iterator<Item = (gen_graphics::ImageId, &[u8])> + '_ {
        self.desktop_windows.owner.windows().filter_map(move |w| {
            let a = self.presentation_vectors(w.app).atlas.as_ref()?;
            (!a.published().is_empty()).then_some((
                gen_graphics::ImageId(gen_graphics::ImageId::PRESENTATION_BASE + u16::from(w.slot)),
                a.pixels(),
            ))
        })
    }
    pub fn presentation_vector_staging(
        &self,
    ) -> impl Iterator<Item = (gen_graphics::ImageId, &[u8])> + '_ {
        self.desktop_windows.owner.windows().filter_map(move |w| {
            self.presentation_vectors(w.app)
                .atlas
                .as_ref()?
                .staging()
                .map(|p| {
                    (
                        gen_graphics::ImageId(
                            gen_graphics::ImageId::PRESENTATION_BASE + u16::from(w.slot),
                        ),
                        p,
                    )
                })
        })
    }
    pub fn publish_presentation_vector(&mut self, image: gen_graphics::ImageId, now: u64) -> bool {
        let Some(window) = self
            .desktop_windows
            .owner
            .windows()
            .find(|w| gen_graphics::ImageId::PRESENTATION_BASE + u16::from(w.slot) == image.0)
        else {
            return false;
        };
        let app = window.app;
        let visible =
            self.desktop_canvas() && !window.minimized && !self.desktop_windows.retiring(app);
        let view = if self.vectors.owns(app) {
            &mut self.vectors
        } else if let Some(resources) = self
            .workspace
            .presentation_mut(app)
            .and_then(|p| p.resources.as_mut())
        {
            &mut resources.vectors
        } else {
            return false;
        };
        let changed = view.atlas.as_mut().is_some_and(|a| a.publish(now));
        if changed {
            view.changed = true;
            if visible {
                // A retained, unfocused owner has no global View::changed
                // flag. Publish one damage obligation, cleared by presented().
                self.mark_dirty();
            } else {
                self.vector_composition_changed();
            }
            self.revision = self.revision.wrapping_add(1);
        }
        changed
    }
    pub fn complete_application_vectors(
        &mut self,
        id: AppId,
        request: u64,
        scene: AppScene,
        assets: Option<Assets>,
        now: u64,
    ) -> bool {
        if self.workspace.task(id).is_none_or(|t| t.request != request)
            || scene.validate().is_err()
            || !View::valid(assets.as_ref(), &scene)
            || !self.admit_application_scene(id, request, &scene)
        {
            return false;
        }
        if self.task_owns_scene(id) {
            if self.vectors.load(id, assets) {
                // Signed resource identity is part of the retained source key.
                self.mark_dirty();
                self.revision = self.revision.wrapping_add(1);
            }
        } else if self.window_mode() == gen_desktop::windows::Mode::Windowed
            && self.desktop_windows.owner.get(id).is_some()
        {
            if self.workspace.presentation(id).is_none() {
                self.workspace.save(id, scene);
            }
            self.workspace.ensure_resources(id);
            if let Some(p) = self.workspace.presentation_mut(id)
                && let Some(resources) = p.resources.as_mut()
            {
                resources.vectors.load(id, assets);
                resources
                    .vectors
                    .scene(id, &scene, now, self.reduced_motion);
                resources
                    .text
                    .update(id, &scene, Some(&p.scene), &mut self.app_stats);
            }
        }
        self.complete_application(id, request, scene, now)
    }
    pub fn complete_application_set(
        &mut self,
        id: AppId,
        request: u64,
        set: gen_app_contract::scene::segmented::SceneSet,
        assets: Option<Assets>,
        now: u64,
    ) -> bool {
        self.complete_application_shared(id, request, Arc::new(set), assets, now)
    }
    pub fn complete_application_shared(
        &mut self,
        id: AppId,
        request: u64,
        set: Arc<gen_app_contract::scene::segmented::SceneSet>,
        assets: Option<Assets>,
        now: u64,
    ) -> bool {
        if self.workspace.task(id).is_none_or(|t| t.request != request)
            || set.validate().is_err()
            || !View::valid_set(assets.as_ref(), &set)
            || !self.admit_application_scene(id, request, set.first())
        {
            return false;
        }
        let scene = *set.first();
        if self.task_owns_scene(id) {
            if self.vectors.load(id, assets) {
                self.mark_dirty();
                self.revision = self.revision.wrapping_add(1);
            }
        } else if self.window_mode() == gen_desktop::windows::Mode::Windowed
            && self.desktop_windows.owner.get(id).is_some()
        {
            self.workspace.save_segments(id, scene, Some(set.clone()));
            self.workspace.ensure_resources(id);
            if let Some(resources) = self
                .workspace
                .presentation_mut(id)
                .and_then(|p| p.resources.as_mut())
            {
                resources.vectors.load(id, assets);
                resources
                    .vectors
                    .scene_set(id, &set, now, self.reduced_motion);
                resources.text.update(id, &scene, None, &mut self.app_stats);
            }
        }
        self.complete_application_segments(id, request, set, now)
    }
    /// One bounded job, called outside scene recording; returns its next wakeup.
    pub fn prepare_vectors(&mut self, now: u64) -> Option<u64> {
        let desktop = self.window_mode() == gen_desktop::windows::Mode::Windowed;
        let desktop_visible = self.desktop_canvas();
        let mut next = None;
        if desktop {
            for p in self.workspace.presentations_mut() {
                if self.vectors.owns(p.id) {
                    continue;
                }
                if let Some(a) = p
                    .resources
                    .as_mut()
                    .and_then(|resources| resources.vectors.atlas.as_mut())
                {
                    let visible =
                        desktop_visible
                            && self.desktop_windows.owner.get(p.id).is_some_and(|w| {
                                !w.minimized && !self.desktop_windows.retiring(w.app)
                            });
                    a.set_visible(visible, now);
                    a.appearance(0xffffffff, self.reduced_motion, now);
                    let _ = a.step(now);
                    next = match (next, a.next_deadline()) {
                        (Some(a), Some(b)) => Some(core::cmp::min(a, b)),
                        (a, b) => a.or(b),
                    };
                }
            }
        }
        let visible = if desktop {
            desktop_visible
                && self.vectors.owner.is_some_and(|id| {
                    self.desktop_windows.owner.get(id).is_some_and(|window| {
                        !window.minimized && !self.desktop_windows.retiring(window.app)
                    })
                })
        } else {
            self.device.screen == DeviceScreen::Session
                && !self.system.covered()
                && self
                    .vectors
                    .owner
                    .is_some_and(|id| self.presented_app().is_some_and(|app| app.id == id))
        };
        let Some(a) = self.vectors.atlas.as_mut() else {
            return next;
        };
        a.set_visible(visible, now);
        a.appearance(0xffffffff, self.reduced_motion, now);
        let _ = a.step(now);
        match (next, a.next_deadline()) {
            (Some(a), Some(b)) => Some(core::cmp::min(a, b)),
            (a, b) => a.or(b),
        }
    }
    pub fn vector_staging(&self) -> Option<&[u8]> {
        self.vectors.atlas.as_ref()?.staging()
    }
    /// Publication can finish an animation or change its next deadline. Query
    /// after publication/upload, rather than retaining the preparation wakeup.
    pub fn vector_deadline(&self) -> Option<u64> {
        if self.session_covered() {
            return None;
        }
        if self.window_mode() == gen_desktop::windows::Mode::Windowed {
            return self
                .desktop_windows
                .owner
                .windows()
                .filter(|window| {
                    self.desktop_canvas()
                        && !window.minimized
                        && !self.desktop_windows.retiring(window.app)
                })
                .filter_map(|window| {
                    let view = if self.vectors.owns(window.app) {
                        &self.vectors
                    } else {
                        &self
                            .workspace
                            .presentation(window.app)?
                            .resources
                            .as_ref()?
                            .vectors
                    };
                    view.atlas.as_ref()?.next_deadline()
                })
                .min();
        }
        self.vectors.atlas.as_ref()?.next_deadline()
    }
    pub fn vector_pixels(&self) -> Option<&[u8]> {
        let a = self.vectors.atlas.as_ref()?;
        (!a.published().is_empty()).then_some(a.pixels())
    }
    pub fn publish_vectors(&mut self, now: u64) -> bool {
        let changed = self.vectors.atlas.as_mut().is_some_and(|a| a.publish(now));
        if changed {
            self.vectors.changed = true;
            self.vector_composition_changed();
            self.revision = self.revision.wrapping_add(1);
        }
        changed
    }
}

impl UiState {
    pub fn retire_vector_pixels(&mut self, now: u64) {
        if let Some(atlas) = self.vectors.atlas.as_mut() {
            atlas.invalidate_pixels(now);
        }
        for p in self.workspace.presentations_mut() {
            if let Some(a) = p
                .resources
                .as_mut()
                .and_then(|resources| resources.vectors.atlas.as_mut())
            {
                a.invalidate_pixels(now);
            }
        }
    }
    pub(crate) fn vector_damage(&self, now: u64) -> Option<Rect> {
        if !self.vector_only(now) || self.window_compositing() || self.app_scene.is_none() {
            return None;
        }
        let scene = self.app_scene.as_ref()?;
        let layout = crate::layout::application::AppLayout::new(crate::HEIGHT as i32, scene.chrome);
        let mut area: Option<Rect> = None;
        for node in self.active_nodes().filter(|n| n.kind == NodeKind::Vector) {
            let r = layout.rect(node, self.application_offset(now));
            area = Some(match area {
                None => r,
                Some(a) => {
                    let x = a.x.min(r.x);
                    let y = a.y.min(r.y);
                    Rect::new(
                        x,
                        y,
                        (a.x + a.w).max(r.x + r.w) - x,
                        (a.y + a.h).max(r.y + r.h) - y,
                    )
                }
            });
        }
        area.map(|r| r.intersection(crate::layout::CANVAS))
    }
}
