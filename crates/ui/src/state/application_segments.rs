//! Retained segmented bodies share the existing chrome, caches and node painter.
//! The 32-node head stays compatible with native history and legacy host APIs.
use super::*;
use alloc::sync::Arc;
use alloc::vec::Vec;
use gen_app_contract::scene::segmented::{PointerPhase, PointerSample};
use gen_app_contract::scene::{AppScene, Node, segmented::SceneSet};
const POINTER_EVENTS: usize = 8;
struct EditedInput {
    id: u16,
    text: Option<gen_app_contract::Text<96>>,
}
impl EditedInput {
    fn clear(&mut self) {
        if let Some(value) = self.text.as_mut() {
            value.clear();
        }
        self.text = None;
    }
}
#[derive(Clone, Copy)]
pub(crate) struct Capture {
    app: AppId,
    node: u16,
    bounds: [u16; 4],
    sample: PointerSample,
    rect: crate::Rect,
    request: u64,
    continuous: bool,
}
#[derive(Default)]
pub(crate) struct Segments {
    pub active: Option<(AppId, Arc<SceneSet>)>,
    pub capture: Option<Capture>,
    pending: [Option<(AppId, PointerSample)>; POINTER_EVENTS],
    previous: Option<[i32; 2]>,
    inputs: Vec<EditedInput>,
}
impl Segments {
    pub fn clear(&mut self) {
        self.active = None;
        self.capture = None;
        self.pending.fill(None);
        self.previous = None;
        for field in &mut self.inputs {
            field.clear();
        }
        self.inputs.clear();
    }
    pub fn pending(&self) -> bool {
        self.pending[0].is_some()
    }
    pub fn edited_mask(&self, set: &SceneSet) -> u128 {
        let mut mask = 0;
        for field in self.inputs.iter().filter(|f| f.text.is_some()) {
            if let Some(index) = set.nodes().position(|node| node.id == field.id) {
                mask |= 1u128 << index;
            }
        }
        mask
    }
    pub fn configure_inputs(&mut self, set: Option<&SceneSet>) {
        for field in &mut self.inputs {
            field.clear();
        }
        let nodes = || {
            set.into_iter()
                .flat_map(|s| s.nodes().skip(gen_app_contract::scene::NODE_CAPACITY))
                .filter(|n| n.kind.input())
        };
        if self.inputs.len() == nodes().count()
            && self.inputs.iter().zip(nodes()).all(|(f, n)| f.id == n.id)
        {
            return;
        }
        self.inputs.clear();
        let count = nodes().count();
        if self.inputs.capacity() < count {
            self.inputs.reserve_exact(count);
        }
        for node in nodes() {
            self.inputs.push(EditedInput {
                id: node.id,
                text: None,
            });
        }
    }
    pub fn edit_input(&mut self, node: u16, text: gen_app_contract::Text<96>) {
        if let Some(field) = self.inputs.iter_mut().find(|f| f.id == node) {
            field.clear();
            field.text = Some(text);
        }
    }
    fn push(&mut self, app: AppId, sample: PointerSample) -> bool {
        let len = self.pending.iter().flatten().count();
        if sample.phase == PointerPhase::Move
            && len > 0
            && let Some((owner, prior)) = self.pending[len - 1]
            && owner == app
            && self.previous.is_some_and(|p| {
                gen_app_contract::scene::segmented::coalesces_move(p, prior, sample)
            })
        {
            self.pending[len - 1] = Some((app, sample));
            return true;
        }
        if sample.phase == PointerPhase::Move && len >= POINTER_EVENTS - 1 {
            self.pending[len] = Some((
                app,
                PointerSample {
                    phase: PointerPhase::Cancel,
                    ..sample
                },
            ));
            self.previous = None;
            return false;
        }
        if len == POINTER_EVENTS {
            return false;
        }
        self.pending[len] = Some((app, sample));
        self.previous = self
            .capture
            .filter(|c| c.app == app)
            .map(|c| [c.sample.x, c.sample.y]);
        true
    }
    pub fn take(&mut self) -> Option<(AppId, PointerSample)> {
        let first = self.pending[0].take()?;
        for index in 0..POINTER_EVENTS - 1 {
            self.pending[index] = self.pending[index + 1].take();
        }
        if self.pending[0].is_none() {
            self.previous = None;
        }
        Some(first)
    }
}
impl Drop for Segments {
    fn drop(&mut self) {
        self.clear();
    }
}
pub(crate) struct SceneView<'a> {
    pub head: &'a AppScene,
    pub set: Option<&'a SceneSet>,
}
impl SceneView<'_> {
    pub fn nodes(&self) -> impl DoubleEndedIterator<Item = &Node> + Clone {
        self.head.nodes.iter().flatten().chain(
            self.set
                .into_iter()
                .flat_map(|s| s.chunks().skip(1))
                .flat_map(|s| s.nodes.iter().flatten()),
        )
    }
}
impl UiState {
    pub(crate) fn application_input_text<'a>(&'a self, app: AppId, node: &'a Node) -> &'a str {
        if self
            .app_segments
            .active
            .as_ref()
            .is_some_and(|(id, _)| *id == app)
            && self
                .active_nodes()
                .any(|active| core::ptr::eq(active, node))
            && let Some(text) = self
                .app_segments
                .inputs
                .iter()
                .find(|f| f.id == node.id)
                .and_then(|f| f.text.as_ref())
        {
            return text.as_str();
        }
        node.text.as_str()
    }
    pub fn application_input_value(&self, node: u16) -> Option<&str> {
        let app = self.presented_app()?.id;
        let field = self
            .active_nodes()
            .find(|n| n.id == node && n.kind.input())?;
        Some(if self.app_input_focus == Some(node) {
            self.app_input.as_str()
        } else {
            self.application_input_text(app, field)
        })
    }
    pub fn application_request(&self, id: AppId) -> Option<u64> {
        if self.session_covered() {
            return None;
        }
        self.workspace.task(id).map(|task| task.request)
    }
    /// A full actor queue supplied an explicit Cancel. Retire local capture too
    /// so a later Up cannot turn the rejected drag into a click.
    pub fn reject_application_pointer(&mut self, id: AppId, sample: PointerSample) {
        let same = |app: AppId, p: PointerSample| {
            app == id
                && p.node == sample.node
                && p.scene_generation == sample.scene_generation
                && p.viewport_revision == sample.viewport_revision
        };
        if self
            .app_segments
            .capture
            .is_some_and(|c| same(c.app, c.sample))
        {
            self.app_segments.capture = None;
        }
        for slot in &mut self.app_segments.pending {
            if slot.is_some_and(|(app, p)| same(app, p)) {
                *slot = None;
            }
        }
        let mut pending = [None; POINTER_EVENTS];
        for (index, event) in self.app_segments.pending.into_iter().flatten().enumerate() {
            pending[index] = Some(event);
        }
        self.app_segments.pending = pending;
        self.mark_dirty();
    }
    pub(super) fn cancel_application_pointer(&mut self, now: u64) {
        if let Some(capture) = self.app_segments.capture.take() {
            self.app_segments.push(
                capture.app,
                PointerSample {
                    phase: PointerPhase::Cancel,
                    timestamp: now.max(capture.sample.timestamp),
                    ..capture.sample
                },
            );
        }
    }
    pub(super) fn application_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
    ) -> Option<Option<Effect>> {
        if let Some(capture) = self.app_segments.capture {
            let current = self.active_nodes().find(|n| n.id == capture.node).copied();
            let scene = self.app_scene.as_ref();
            let valid = !self.session_covered()
                && self.presented_app().is_some_and(|a| a.id == capture.app)
                && self.application_request(capture.app) == Some(capture.request)
                && current.is_some_and(|n| {
                    n.kind == gen_app_contract::scene::NodeKind::Canvas
                        && [n.x, n.y, n.width, n.height] == capture.bounds
                        && n.continuous_capture() == capture.continuous
                })
                && scene
                    .and_then(|s| s.viewport)
                    .is_some_and(|v| v.revision == capture.sample.viewport_revision)
                && (capture.continuous
                    || self.application_scene_generation() == capture.sample.scene_generation)
                && current.is_some_and(|n| {
                    self.application_layout()
                        .rect(&n, self.application_offset(now))
                        == capture.rect
                });
            if !valid || phase == Phase::Cancel || phase == Phase::Down {
                self.cancel_application_pointer(now);
                self.mark_dirty();
                return Some(None);
            }
            let area = self.application_layout();
            let sample = PointerSample {
                phase: if phase == Phase::Up {
                    PointerPhase::Up
                } else {
                    PointerPhase::Move
                },
                x: (x - area.content.x).clamp(-65535, 65535),
                y: (y - area.content.y - self.application_offset(now)).clamp(-65535, 65535),
                timestamp: now.max(capture.sample.timestamp),
                ..capture.sample
            };
            let queued = self.app_segments.push(capture.app, sample);
            self.app_segments.capture = if phase == Phase::Up || !queued {
                None
            } else {
                Some(Capture { sample, ..capture })
            };
            self.mark_dirty();
            return Some(None);
        }
        if phase != Phase::Down
            || self.closing
            || self.search_visible()
            || self.native_routes.presented()
            || self.window_compositing()
        {
            return None;
        }
        let app = self.presented_app()?.id;
        if self.window_mode() == gen_desktop::windows::Mode::Windowed {
            if self.desktop_windows_interacting() {
                return None;
            }
            let top =
                self.desktop_windows.owner.windows().rev().find(|w| {
                    !w.minimized && super::desktop_windows::rect(w.bounds).contains(x, y)
                })?;
            if top.app != app {
                return None;
            }
        }
        let Action::AppEvent(owner, gen_app_contract::scene::AppEvent::Activate(id)) =
            layout::application::hit(self, app, x, y, now)?
        else {
            return None;
        };
        let node = self
            .active_nodes()
            .find(|n| n.id == id && n.kind == gen_app_contract::scene::NodeKind::Canvas)
            .copied()?;
        if owner != app || self.app_segments.pending() {
            return Some(None);
        }
        let viewport = self.app_scene.as_ref()?.viewport?;
        let area = self.application_layout();
        let offset = self.application_offset(now);
        let sample = PointerSample {
            node: id,
            pointer: 0,
            phase: PointerPhase::Down,
            x: x - area.content.x,
            y: y - area.content.y - offset,
            timestamp: now,
            viewport_revision: viewport.revision,
            scene_generation: self.application_scene_generation(),
        };
        if sample.validate().is_err() {
            return Some(None);
        }
        self.press = None;
        self.app_segments.capture = Some(Capture {
            app,
            node: id,
            bounds: [node.x, node.y, node.width, node.height],
            sample,
            rect: area.rect(&node, offset),
            request: self.application_request(app)?,
            continuous: node.continuous_capture(),
        });
        self.app_segments.push(app, sample);
        self.mark_dirty();
        Some(None)
    }
    fn application_scene_generation(&self) -> u64 {
        self.app_segments.active.as_ref().map_or_else(
            || {
                self.app_scene
                    .as_ref()
                    .and_then(|s| s.viewport)
                    .map_or(0, |v| u64::from(v.revision))
            },
            |(_, s)| s.generation(),
        )
    }
    pub(super) fn reconcile_application_pointer(
        &mut self,
        id: AppId,
        scene: &AppScene,
        set: Option<&SceneSet>,
        now: u64,
    ) {
        let Some(capture) = self.app_segments.capture.filter(|c| c.app == id) else {
            return;
        };
        let view = SceneView { head: scene, set };
        let generation = set.map_or_else(
            || scene.viewport.map_or(0, |v| u64::from(v.revision)),
            SceneSet::generation,
        );
        if (!capture.continuous && generation != capture.sample.scene_generation)
            || self.application_request(id) != Some(capture.request)
            || scene
                .viewport
                .is_none_or(|v| v.revision != capture.sample.viewport_revision)
            || self
                .app_scene
                .as_ref()
                .is_none_or(|s| s.chrome != scene.chrome)
            || !view.nodes().any(|n| {
                n.id == capture.node
                    && n.kind == gen_app_contract::scene::NodeKind::Canvas
                    && [n.x, n.y, n.width, n.height] == capture.bounds
                    && n.continuous_capture() == capture.continuous
            })
        {
            self.cancel_application_pointer(now);
        }
    }
    pub(crate) fn retained_scene_set_bytes(&self) -> usize {
        // Active/preview/history share one allocation. Count each immutable set
        // exactly once without allocating a map on the rendering path.
        let mut seen = [0usize;
            1 + gen_app_contract::APP_CAPACITY + 12 * gen_app_contract::PRESENTATION_CAPACITY + 1];
        let (mut count, mut bytes) = (
            0,
            self.app_segments.inputs.capacity() * core::mem::size_of::<EditedInput>(),
        );
        for set in self
            .app_segments
            .active
            .iter()
            .map(|(_, s)| s)
            .chain(
                self.workspace
                    .presentations()
                    .filter_map(|p| p.segments.as_ref()),
            )
            .chain(self.native_routes.scene_sets())
        {
            let address = Arc::as_ptr(set) as usize;
            if !seen[..count].contains(&address) {
                seen[count] = address;
                count += 1;
                bytes += set.retained_bytes() + 2 * core::mem::size_of::<usize>();
            }
        }
        bytes
    }
    pub(crate) fn scene_view<'a>(&'a self, id: AppId, scene: &'a AppScene) -> SceneView<'a> {
        let set = self
            .app_segments
            .active
            .as_ref()
            .filter(|(owner, _)| *owner == id)
            .filter(|_| {
                self.app_scene
                    .as_ref()
                    .is_some_and(|current| core::ptr::eq(current, scene))
            })
            .map(|(_, s)| &**s)
            .or_else(|| {
                self.workspace
                    .presentation(id)
                    .filter(|p| core::ptr::eq(&*p.scene, scene))
                    .and_then(|p| p.segments.as_deref())
            })
            .or_else(|| self.native_routes.scene_set(id, scene));
        SceneView { head: scene, set }
    }
    pub(crate) fn scene_nodes<'a>(
        &'a self,
        id: AppId,
        scene: &'a AppScene,
    ) -> impl DoubleEndedIterator<Item = &'a Node> + Clone {
        let set = self.scene_view(id, scene).set;
        scene.nodes.iter().flatten().chain(
            set.into_iter()
                .flat_map(|s| s.chunks().skip(1))
                .flat_map(|s| s.nodes.iter().flatten()),
        )
    }
    pub(crate) fn active_nodes(&self) -> impl DoubleEndedIterator<Item = &Node> + Clone {
        self.app_scene.iter().flat_map(|scene| {
            self.scene_nodes(
                self.app_segments
                    .active
                    .as_ref()
                    .map_or(AppId::Notes, |(id, _)| *id),
                scene,
            )
        })
    }
    pub(crate) fn complete_application_segments(
        &mut self,
        id: AppId,
        request: u64,
        set: Arc<SceneSet>,
        now: u64,
    ) -> bool {
        let scene = *set.first();
        if self.workspace.task(id).is_none_or(|t| t.request != request)
            || !self.admit_application_scene(id, request, &scene)
        {
            return false;
        }
        if let Some(task) = self
            .workspace
            .tasks
            .iter_mut()
            .flatten()
            .find(|t| t.id == id)
        {
            task.ready = true;
        }
        self.workspace.save_segments(id, scene, Some(set.clone()));
        if self.window_mode() == gen_desktop::windows::Mode::Windowed
            && self.desktop_windows.owner.get(id).is_some()
        {
            self.workspace.ensure_resources(id);
            self.desktop_scene_committed(id, &scene);
        }
        self.show_application_segments(id, scene, Some(set), now);
        self.queue_desktop_viewport(id);
        true
    }
}
