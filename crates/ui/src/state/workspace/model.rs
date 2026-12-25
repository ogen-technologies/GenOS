//! Bounded live-task identities, semantic window surfaces and return destinations.
use crate::Rect;
use crate::state::Axis;
use crate::state::navigation::{Destination, Navigation};
use alloc::boxed::Box;
use gen_app_contract::{AppId, scene::AppScene};
pub(crate) const WINDOW_MS: u64 = 320;
const PREVIEWS: usize = gen_app_contract::APP_CAPACITY;
/// The return destination is captured at each activation, independently of app state.
#[derive(Clone, Copy)]
pub(crate) struct LauncherReturn {
    pub destination: Destination,
    pub apps: i32,
    pub widgets: i32,
    pub open_tasks: crate::state::open_tasks::Position,
}
#[derive(Clone)]
pub(crate) struct SettingsWindow {
    pub destination: Destination,
    pub history: Navigation,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppMount {
    Window,
    Communication(gen_app_contract::communication::Tab),
}
#[derive(Clone, Copy)]
pub(crate) struct Task {
    pub id: AppId,
    pub mount: AppMount,
    pub request: u64,
    pub origin: Rect,
    pub instance: Option<u64>,
    pub ready: bool,
    /// A validated response for this request reached the UI. Viewport
    /// negotiation may still precede a drawable responsive scene.
    pub admitted: bool,
    /// Presentation admission only; lifecycle and service requests stay immediate.
    pub rail_after: u64,
    pub launcher: Option<LauncherReturn>,
}
pub(crate) struct Preview {
    pub id: AppId,
    pub scene: Box<AppScene>,
    pub segments: Option<alloc::sync::Arc<gen_app_contract::scene::segmented::SceneSet>>,
    /// Only admitted desktop windows retain prepared presentation resources.
    /// Keeping the owner indirect avoids multiplying its stack footprint by
    /// the 64 task identities, while only eight windows can consume this heap.
    pub resources: Option<Box<PresentationResources>>,
}
pub(crate) struct PresentationResources {
    pub text: crate::application_cache::TextCache,
    pub vectors: crate::vectors::View,
}
impl PresentationResources {
    fn new() -> Self {
        Self {
            text: crate::application_cache::TextCache::new(),
            vectors: crate::vectors::View::new(),
        }
    }
}
impl Drop for PresentationResources {
    fn drop(&mut self) {
        self.text.clear();
        self.vectors.clear();
    }
}
impl Drop for Preview {
    fn drop(&mut self) {
        self.scene.clear();
    }
}
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Finish {
    Stay,
    Home,
    Parent,
}
#[derive(Clone, Copy)]
pub(crate) struct Motion {
    pub from: Rect,
    pub to: Rect,
    pub from_radius: i32,
    pub to_radius: i32,
    pub start: u64,
    pub finish: Finish,
    pub background: crate::Screen,
}
impl Motion {
    pub fn progress(self, now: u64) -> i32 {
        crate::state::pager::ease(now.saturating_sub(self.start), WINDOW_MS)
    }
    pub fn rect(self, now: u64) -> Rect {
        interpolate(self.from, self.to, self.progress(now))
    }
    pub fn radius(self, now: u64) -> i32 {
        self.from_radius + (self.to_radius - self.from_radius) * self.progress(now) / 1024
    }
}
pub(crate) fn interpolate(a: Rect, b: Rect, p: i32) -> Rect {
    let mix = |x, y| x + (y - x) * p.clamp(0, 1024) / 1024;
    Rect::new(mix(a.x, b.x), mix(a.y, b.y), mix(a.w, b.w), mix(a.h, b.h))
}
#[derive(Clone, Copy)]
pub(crate) struct Gesture {
    pub pending: bool,
    pub x: i32,
    pub y: i32,
    pub last_x: i32,
    pub last_y: i32,
    pub(in crate::state) axis: Axis,
    pub window_origin: Option<(Rect, i32)>,
}
pub(crate) struct Workspace {
    pub tasks: [Option<Task>; gen_app_contract::APP_CAPACITY],
    previews: [Option<Preview>; PREVIEWS],
    pub sequence: u64,
    pub settings: Option<SettingsWindow>,
    pub gesture: Option<Gesture>,
    pub motion: Option<Motion>,
    pending_closes: [Option<AppId>; gen_app_contract::APP_CAPACITY],
}
impl Workspace {
    pub fn presentation(&self, id: AppId) -> Option<&Preview> {
        self.previews.iter().flatten().find(|p| p.id == id)
    }
    pub fn presentation_mut(&mut self, id: AppId) -> Option<&mut Preview> {
        self.previews.iter_mut().flatten().find(|p| p.id == id)
    }
    pub fn presentations_mut(&mut self) -> impl Iterator<Item = &mut Preview> {
        self.previews.iter_mut().flatten()
    }
    pub fn presentations(&self) -> impl Iterator<Item = &Preview> {
        self.previews.iter().flatten()
    }
    /// Called at scene entry/update, never while drawing or moving a pointer.
    pub fn ensure_resources(&mut self, id: AppId) {
        if let Some(p) = self.presentation_mut(id) {
            p.resources
                .get_or_insert_with(|| Box::new(PresentationResources::new()));
        }
    }
    pub const fn new() -> Self {
        Self {
            tasks: [None; gen_app_contract::APP_CAPACITY],
            previews: [const { None }; PREVIEWS],
            sequence: 0,
            settings: None,
            gesture: None,
            motion: None,
            pending_closes: [None; gen_app_contract::APP_CAPACITY],
        }
    }
    pub fn count(&self) -> usize {
        self.tasks.iter().flatten().count()
    }
    pub fn task(&self, id: AppId) -> Option<Task> {
        self.tasks.iter().flatten().find(|t| t.id == id).copied()
    }
    pub fn preview(&self, id: AppId) -> Option<&AppScene> {
        self.previews
            .iter()
            .flatten()
            .find(|p| p.id == id)
            .map(|p| &*p.scene)
    }
    pub fn save(&mut self, id: AppId, scene: AppScene) {
        self.save_segments(id, scene, None);
    }
    pub fn save_segments(
        &mut self,
        id: AppId,
        scene: AppScene,
        segments: Option<alloc::sync::Arc<gen_app_contract::scene::segmented::SceneSet>>,
    ) {
        if self.task(id).is_none() {
            return;
        }
        if let Some(p) = self.previews.iter_mut().flatten().find(|p| p.id == id) {
            if *p.scene != scene {
                p.scene.clear();
                *p.scene = scene;
            }
            p.segments = segments;
            return;
        }
        let slot = self.previews.iter().position(Option::is_none);
        if let Some(slot) = slot {
            self.previews[slot] = Some(Preview {
                id,
                scene: Box::new(scene),
                segments,
                resources: None,
            });
        }
    }
    pub fn forget(&mut self, id: AppId) {
        if id == AppId::Settings {
            self.settings = None;
        }
        for p in &mut self.previews {
            if p.as_ref().is_some_and(|p| p.id == id) {
                *p = None;
            }
        }
    }
    pub fn remove(&mut self, id: AppId) {
        if let Some(i) = self
            .tasks
            .iter()
            .position(|t| t.is_some_and(|t| t.id == id))
        {
            self.tasks[i..].rotate_left(1);
            self.tasks[self.tasks.len() - 1] = None;
        }
    }
    pub fn open(&mut self, id: AppId, origin: Rect) -> Option<u64> {
        if self.task(id).is_none() && self.count() == self.tasks.len() {
            return None;
        }
        self.sequence = self.sequence.checked_add(1)?;
        // A reopened identity cannot be stopped by a not-yet-dispatched close.
        for pending in &mut self.pending_closes {
            if *pending == Some(id) {
                *pending = None;
            }
        }
        let previous = self.task(id);
        let launcher = previous.and_then(|t| t.launcher);
        self.remove(id);
        self.tasks.rotate_right(1);
        self.tasks[0] = Some(Task {
            id,
            mount: AppMount::Window,
            request: self.sequence,
            origin,
            instance: None,
            ready: id == AppId::Terminal,
            admitted: id == AppId::Terminal,
            rail_after: previous.map_or(0, |t| t.rail_after),
            launcher,
        });
        Some(self.sequence)
    }
    pub fn clear(&mut self) {
        self.tasks.fill(None);
        self.previews.fill_with(|| None);
        self.settings = None;
        self.gesture = None;
        self.motion = None;
        self.pending_closes.fill(None);
        // Requests issued before lock/close must never match a later opening.
    }
    pub fn queue_closes(&mut self) {
        // Snapshot only represented live identities; no manager-wide operation.
        for task in self.tasks.iter().flatten() {
            if task.id == AppId::Terminal || self.pending_closes.contains(&Some(task.id)) {
                continue;
            }
            if let Some(slot) = self.pending_closes.iter_mut().find(|slot| slot.is_none()) {
                *slot = Some(task.id);
            }
        }
        self.tasks.fill(None);
        self.previews.fill_with(|| None);
        self.settings = None;
        self.gesture = None;
        self.motion = None;
    }
    pub fn take_pending_close(&mut self) -> Option<AppId> {
        self.pending_closes.iter_mut().find_map(Option::take)
    }
    pub fn animating(&self, now: u64) -> bool {
        self.motion
            .is_some_and(|m| now < m.start.saturating_add(WINDOW_MS))
    }
}

impl crate::open_tasks::Identity for Task {
    fn app_id(&self) -> AppId {
        self.id
    }
}
