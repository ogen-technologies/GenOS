//! Windowed presentation owns only public geometry/capture. Task authority and
//! retained, erasable scenes remain in the ordinary workspace owner.
use super::*;
use crate::Rect;
use gen_app_contract::scene::ViewportMetrics;
use gen_desktop::windows::{
    Bounds, Mode, Placement, PlacementPolicy, ResizeEdges, Window, WindowId,
};
mod motion;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewportRequest {
    pub app: AppId,
    pub request: u64,
    /// Windowed: the real window incarnation. Immersive: the owned
    /// presentation identity `{app,generation:Task.request}` (no fake window).
    pub window: WindowId,
    pub viewport: ViewportMetrics,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScrollRequest {
    pub app: AppId,
    pub request: u64,
    pub window: WindowId,
    pub viewport_revision: u32,
    pub offset: u32,
}
#[derive(Clone, Copy)]
struct PendingViewport {
    value: ViewportRequest,
    pending: bool,
    scroll: Option<(u32, bool)>,
}

const BAR: i32 = if layout::desktop::ENABLED {
    gen_desktop::windows::DESKTOP_TITLEBAR_HEIGHT
} else {
    gen_desktop::windows::TITLEBAR_HEIGHT
};
const INSET: i32 = gen_desktop::windows::FRAME_INSET;
const BACK: i32 = gen_desktop::windows::BACK_HEIGHT;
#[derive(Clone, Copy)]
enum Handle {
    Move,
    Resize(ResizeEdges),
    Minimize,
    Maximize,
    Close,
    Back,
    Content(Option<Action>, i32),
}
#[derive(Clone, Copy)]
struct Capture {
    app: AppId,
    request: u64,
    handle: Handle,
    origin: Bounds,
    previous: Window,
    x: i32,
    y: i32,
    moved: bool,
}
pub(crate) struct DesktopWindows {
    pub mode: Mode,
    pub owner: gen_desktop::windows::Workspace,
    capture: Option<Capture>,
    pub opening: Option<(AppId, u64)>,
    viewports: [Option<PendingViewport>; gen_desktop::windows::CAPACITY],
    viewport_sequence: u32,
    pub damage: crate::DamageSet,
    focus: Option<(WindowId, u16)>,
    transitions: [Option<motion::Transition>; gen_desktop::windows::CAPACITY],
    pub presentation_at: u64,
    pub preview: Option<(AppId, Placement, Bounds)>,
    title_click: Option<(WindowId, u64)>,
    pub hover: Option<(WindowId, ResizeEdges)>,
}
impl DesktopWindows {
    pub(crate) fn retiring(&self, app: AppId) -> bool {
        self.owner.get(app).is_some_and(|w| {
            self.transitions[usize::from(w.slot)]
                .is_some_and(|m| m.window == w.id() && m.finish != motion::Finish::Resize)
        })
    }
    pub const fn new() -> Self {
        Self {
            mode: Mode::Immersive,
            owner: gen_desktop::windows::Workspace::new(if layout::desktop::ENABLED {
                gen_desktop::windows::desktop_work_area(crate::WIDTH as i32, crate::HEIGHT as i32)
            } else {
                gen_desktop::windows::work_area(crate::WIDTH as i32, crate::HEIGHT as i32)
            })
            .with_policy(if layout::desktop::ENABLED {
                PlacementPolicy::Desktop
            } else {
                PlacementPolicy::Contained
            }),
            capture: None,
            opening: None,
            viewports: [None; gen_desktop::windows::CAPACITY],
            viewport_sequence: 0,
            damage: crate::DamageSet::full(),
            focus: None,
            transitions: [None; gen_desktop::windows::CAPACITY],
            presentation_at: 0,
            preview: None,
            title_click: None,
            hover: None,
        }
    }
    pub fn clear(&mut self) {
        self.owner.clear();
        self.capture = None;
        self.opening = None;
        self.viewports.fill(None);
        self.damage = crate::DamageSet::full();
        self.focus = None;
        self.transitions.fill(None);
        self.presentation_at = 0;
        self.preview = None;
        self.title_click = None;
        self.hover = None;
    }
}
pub(crate) fn rect(bounds: Bounds) -> Rect {
    Rect::new(bounds.x, bounds.y, bounds.width, bounds.height)
}

impl UiState {
    fn desktop_scene(&self, app: AppId) -> Option<&gen_app_contract::scene::AppScene> {
        if self.task_owns_scene(app) {
            self.app_scene
                .as_ref()
                .or_else(|| self.workspace.preview(app))
        } else {
            self.workspace.preview(app)
        }
    }
    pub fn desktop_keyboard_target(&self) -> Option<(u16, Rect)> {
        let (window, node) = self.desktop_windows.focus?;
        if !self.desktop_canvas()
            || self.presented_app().is_none_or(|app| app.id != window.app)
            || self.desktop_windows.owner.get(window.app)?.id() != window
        {
            return None;
        }
        let scene = self.app_scene.as_ref()?;
        let node = self.active_nodes().find(|n| n.id == node)?;
        let area = self.desktop_layout(window.app)?;
        Some((
            node.id,
            area.rect(node, self.desktop_content_offset(window.app, Some(scene))),
        ))
    }
    pub(super) fn desktop_key(
        &mut self,
        code: gen_hal::KeyCode,
        reverse: bool,
        now: u64,
    ) -> Option<Option<Effect>> {
        use gen_app_contract::scene::NodeKind;
        if !self.desktop_canvas() {
            return None;
        }
        if layout::desktop::ENABLED && self.modal == Some(Modal::Application(AppId::Settings)) {
            return None;
        }
        let app = self.presented_app()?;
        let window = self.desktop_windows.owner.get(app.id)?;
        if code == gen_hal::KeyCode::Tab {
            self.app_scene.as_ref()?;
            let mut nodes = [0u16; gen_app_contract::scene::segmented::NODE_CAPACITY];
            let mut len = 0;
            for n in self.active_nodes().filter(|n| {
                n.kind.input()
                    || n.kind.circular()
                    || matches!(n.kind, NodeKind::Row | NodeKind::Command)
            }) {
                nodes[len] = n.id;
                len += 1;
            }
            if len == 0 {
                return Some(None);
            }
            let old = self
                .desktop_windows
                .focus
                .filter(|(id, _)| *id == window.id())
                .map(|(_, node)| node)
                .or(self.app_input_focus);
            let current = old.and_then(|id| nodes[..len].iter().position(|n| *n == id));
            let next = current.map_or(if reverse { len - 1 } else { 0 }, |n| {
                if reverse {
                    (n + len - 1) % len
                } else {
                    (n + 1) % len
                }
            });
            let node = nodes[next];
            let input = self.active_nodes().any(|n| n.id == node && n.kind.input());
            self.desktop_windows.focus = Some((window.id(), node));
            if input {
                self.focus_application_input(node, now);
                self.keyboard.hide(now, true);
            } else {
                self.clear_application_input();
                self.keyboard.blur();
            }
            if let (Some((_, r)), Some(area)) =
                (self.desktop_keyboard_target(), self.desktop_layout(app.id))
            {
                let delta = if r.y < area.content.y {
                    r.y - area.content.y
                } else {
                    (r.y + r.h - area.content.y - area.content.h).max(0)
                };
                if delta != 0 {
                    let maximum = self.desktop_scroll_max(app.id);
                    self.desktop_windows.owner.scroll(
                        app.id,
                        self.desktop_scroll(app.id).saturating_add(delta),
                        maximum,
                    );
                    self.queue_desktop_scroll(app.id);
                }
            }
            self.system_changed();
            return Some(None);
        }
        if matches!(code, gen_hal::KeyCode::Enter | gen_hal::KeyCode::Space)
            && self.app_input_focus.is_none()
            && let Some((id, node)) = self.desktop_windows.focus
            && id == window.id()
        {
            return Some(self.activate(
                Action::AppEvent(app.id, gen_app_contract::scene::AppEvent::Activate(node)),
                now,
            ));
        }
        None
    }
    pub fn desktop_damage(&self) -> crate::DamageSet {
        self.desktop_windows.damage
    }
    pub(crate) fn mark_desktop_region(&mut self, rect: Rect) {
        let mut damage = self.desktop_windows.damage;
        self.mark_dirty();
        damage.add(rect);
        self.desktop_windows.damage = damage;
    }
    fn constrained_desktop_bounds(&self, app: AppId, mut bounds: Bounds) -> Bounds {
        if layout::desktop::ENABLED && app == AppId::Settings {
            bounds.width = bounds.width.max(560);
            bounds.height = bounds.height.max(400);
        }
        if let Some(c) = self.catalog_item(app).and_then(|c| c.viewport) {
            let maximized = self
                .desktop_windows
                .owner
                .get(app)
                .is_some_and(|w| w.maximized());
            let work = self.desktop_windows.owner.work_area();
            let back = self
                .workspace
                .preview(app)
                .is_some_and(|s| s.chrome.can_go_back);
            let chrome = BAR + INSET + if back { BACK } else { 0 };
            bounds.width = bounds.width.clamp(
                i32::from(c.min_width) + INSET * 2,
                if maximized {
                    work.width
                } else {
                    i32::from(c.max_width) + INSET * 2
                },
            );
            bounds.height = bounds.height.clamp(
                i32::from(c.min_height) + chrome,
                if maximized {
                    work.height
                } else {
                    i32::from(c.max_height) + chrome
                },
            );
        }
        self.desktop_windows.owner.fitted(bounds)
    }
    /// Background drains this latest-only queue after task admission. Drawing
    /// and pointer tracking never invoke an application or perform I/O.
    pub fn take_viewport_request(&mut self) -> Option<ViewportRequest> {
        if self.session_covered() {
            return None;
        }
        let current = self.desktop_windows.viewports.map(|slot| {
            slot.is_some_and(|s| {
                self.viewport_presentation(s.value.app) == Some(s.value.window)
                    && (self.window_mode() == Mode::Windowed || self.task_owns_scene(s.value.app))
            })
        });
        for (index, slot) in self
            .desktop_windows
            .viewports
            .iter_mut()
            .enumerate()
            .filter_map(|(i, s)| s.as_mut().map(|s| (i, s)))
        {
            if slot.pending
                && self
                    .workspace
                    .task(slot.value.app)
                    .is_some_and(|t| t.request == slot.value.request && (t.ready || t.admitted))
                && current[index]
            {
                slot.pending = false;
                return Some(slot.value);
            }
        }
        None
    }
    pub fn take_scroll_request(&mut self) -> Option<ScrollRequest> {
        let retiring = self
            .desktop_windows
            .transitions
            .map(|m| m.is_some_and(|m| m.finish != motion::Finish::Resize));
        for slot in self.desktop_windows.viewports.iter_mut().flatten() {
            if let Some((offset, pending)) = slot.scroll.as_mut()
                && *pending
                && self
                    .workspace
                    .task(slot.value.app)
                    .is_some_and(|t| t.ready && t.request == slot.value.request)
                && self
                    .desktop_windows
                    .owner
                    .get(slot.value.app)
                    .is_some_and(|w| w.id() == slot.value.window && !retiring[usize::from(w.slot)])
            {
                *pending = false;
                return Some(ScrollRequest {
                    app: slot.value.app,
                    request: slot.value.request,
                    window: slot.value.window,
                    viewport_revision: slot.value.viewport.revision,
                    offset: *offset,
                });
            }
        }
        None
    }
    /// A rejected queue admission may only rearm the current coalesced value.
    /// This public metadata callback performs no drawing, allocation or I/O.
    pub fn retry_viewport_request(&mut self, request: ViewportRequest) -> bool {
        if self.session_covered()
            || self.desktop_windows.retiring(request.app)
            || self.workspace.task(request.app).is_none_or(|task| {
                task.request != request.request || !(task.ready || task.admitted)
            })
            || self.viewport_presentation(request.app) != Some(request.window)
        {
            return false;
        }
        let Some(slot) = self
            .desktop_windows
            .viewports
            .iter_mut()
            .flatten()
            .find(|slot| slot.value == request)
        else {
            return false;
        };
        slot.pending = true;
        true
    }
    pub fn retry_scroll_request(&mut self, request: ScrollRequest) -> bool {
        if self.session_covered()
            || self.desktop_windows.retiring(request.app)
            || self
                .workspace
                .task(request.app)
                .is_none_or(|task| task.request != request.request || !task.ready)
            || self
                .desktop_windows
                .owner
                .get(request.app)
                .is_none_or(|window| window.id() != request.window)
        {
            return false;
        }
        let Some(slot) = self
            .desktop_windows
            .viewports
            .iter_mut()
            .flatten()
            .find(|slot| {
                slot.value.app == request.app
                    && slot.value.request == request.request
                    && slot.value.window == request.window
                    && slot.value.viewport.revision == request.viewport_revision
            })
        else {
            return false;
        };
        let Some((offset, pending)) = slot.scroll.as_mut() else {
            return false;
        };
        if *offset != request.offset {
            return false;
        }
        *pending = true;
        true
    }
    fn queue_desktop_scroll(&mut self, app: AppId) {
        let Some(offset) = self.desktop_windows.owner.get(app).map(|w| w.scroll as u32) else {
            return;
        };
        if self
            .workspace
            .preview(app)
            .is_some_and(|s| s.scroll.is_some())
            && let Some(slot) = self
                .desktop_windows
                .viewports
                .iter_mut()
                .flatten()
                .find(|s| s.value.app == app)
            && slot.scroll.is_none_or(|(old, _)| old != offset)
        {
            slot.scroll = Some((offset, true));
        }
    }
    pub(crate) fn queue_desktop_viewport(&mut self, app: AppId) {
        if self.window_mode() == Mode::Immersive {
            self.queue_immersive_viewport(app);
            return;
        }
        if app == AppId::Terminal || layout::desktop::ENABLED && app == AppId::Settings {
            return;
        }
        let Some(mut window) = self.desktop_windows.owner.get(app) else {
            return;
        };
        let bounds = self.constrained_desktop_bounds(app, window.bounds);
        if bounds != window.bounds {
            self.desktop_windows.owner.constrain(app, bounds);
            window.bounds = bounds;
        }
        let Some(task) = self.workspace.task(app) else {
            return;
        };
        let back = self
            .workspace
            .preview(app)
            .is_some_and(|s| s.chrome.can_go_back);
        let index = self
            .desktop_windows
            .viewports
            .iter()
            .position(|s| s.is_some_and(|s| s.value.app == app))
            .or_else(|| {
                self.desktop_windows.viewports.iter().position(|s| {
                    s.is_none_or(|s| self.desktop_windows.owner.get(s.value.app).is_none())
                })
            });
        let Some(index) = index else {
            return;
        };
        let (mut width, mut height) = (
            (window.bounds.width - INSET * 2).clamp(1, 1600) as u16,
            (window.bounds.height - BAR - INSET - if back { BACK } else { 0 }).clamp(1, 1200)
                as u16,
        );
        if let Some(c) = self.catalog_item(app).and_then(|c| c.viewport) {
            width = width.clamp(c.min_width, c.max_width);
            height = height.clamp(c.min_height, c.max_height);
        }
        let v = ViewportMetrics {
            width,
            height,
            ..ViewportMetrics::legacy()
        };
        if self.desktop_windows.viewports[index].is_some_and(|s| {
            s.value.window == window.id()
                && s.value.request == task.request
                && s.value.viewport.same_geometry(v)
        }) {
            return;
        }
        let Some(revision) = self.desktop_windows.viewport_sequence.checked_add(1) else {
            return;
        };
        self.desktop_windows.viewport_sequence = revision;
        self.desktop_windows.viewports[index] = Some(PendingViewport {
            value: ViewportRequest {
                app,
                request: task.request,
                window: window.id(),
                viewport: ViewportMetrics { revision, ..v },
            },
            pending: true,
            scroll: None,
        });
    }
    fn viewport_presentation(&self, app: AppId) -> Option<WindowId> {
        if self.window_mode() == Mode::Windowed {
            if self.desktop_windows.retiring(app) {
                return None;
            }
            self.desktop_windows.owner.get(app).map(|w| w.id())
        } else {
            self.catalog_item(app)
                .filter(|c| c.project || c.id == AppId::Studio)?;
            self.workspace.task(app).map(|t| WindowId {
                app,
                generation: t.request,
            })
        }
    }
    fn queue_immersive_viewport(&mut self, app: AppId) {
        if !self.task_owns_scene(app) {
            return;
        }
        let Some(window) = self.viewport_presentation(app) else {
            return;
        };
        let Some(task) = self.workspace.task(app) else {
            return;
        };
        let chrome = self
            .workspace
            .preview(app)
            .map_or_else(gen_app_contract::scene::ViewChrome::default, |s| s.chrome);
        let content = layout::application::AppLayout::host_immersive(chrome).content;
        let (mut width, mut height) = (
            content.w.min(i32::from(ViewportMetrics::MAX_WIDTH)).max(1) as u16,
            content.h.min(i32::from(ViewportMetrics::MAX_HEIGHT)).max(1) as u16,
        );
        if let Some(c) = self.catalog_item(app).and_then(|c| c.viewport) {
            if width < c.min_width || height < c.min_height {
                return;
            }
            width = width.min(c.max_width);
            height = height.min(c.max_height);
        }
        let value = ViewportMetrics {
            width,
            height,
            ..ViewportMetrics::legacy()
        };
        if self.desktop_windows.viewports.iter().flatten().any(|s| {
            s.value.app == app
                && s.value.request == task.request
                && s.value.window == window
                && s.value.viewport.same_geometry(value)
        }) {
            return;
        }
        let index = self
            .desktop_windows
            .viewports
            .iter()
            .position(|s| s.is_some_and(|s| s.value.app == app))
            .or_else(|| {
                self.desktop_windows
                    .viewports
                    .iter()
                    .position(Option::is_none)
            })
            .or_else(|| {
                self.desktop_windows
                    .viewports
                    .iter()
                    .position(|s| s.is_some_and(|s| !self.task_owns_scene(s.value.app)))
            });
        let Some(index) = index else {
            return;
        };
        let Some(revision) = self.desktop_windows.viewport_sequence.checked_add(1) else {
            return;
        };
        self.desktop_windows.viewport_sequence = revision;
        self.desktop_windows.viewports[index] = Some(PendingViewport {
            value: ViewportRequest {
                app,
                request: task.request,
                window,
                viewport: ViewportMetrics { revision, ..value },
            },
            pending: true,
            scroll: None,
        });
    }
    pub(crate) fn application_accepts_scene(
        &self,
        app: AppId,
        scene: &gen_app_contract::scene::AppScene,
    ) -> bool {
        if self.window_mode() == Mode::Windowed {
            return self.desktop_accepts_scene(app, scene);
        }
        if !self
            .catalog_item(app)
            .is_some_and(|c| c.project || c.id == AppId::Studio)
        {
            return true;
        }
        scene.viewport.is_none_or(|viewport| {
            self.desktop_windows.viewports.iter().flatten().any(|s| {
                s.value.app == app
                    && s.value.viewport == viewport
                    && self.viewport_presentation(app) == Some(s.value.window)
                    && self
                        .workspace
                        .task(app)
                        .is_some_and(|t| t.request == s.value.request)
            })
        })
    }
    pub(crate) fn admit_application_scene(
        &mut self,
        app: AppId,
        request: u64,
        scene: &gen_app_contract::scene::AppScene,
    ) -> bool {
        let Some(task) = self
            .workspace
            .tasks
            .iter_mut()
            .flatten()
            .find(|t| t.id == app && t.request == request)
        else {
            return false;
        };
        task.admitted = true;
        let accepted = self.application_accepts_scene(app, scene);
        if !accepted {
            self.queue_desktop_viewport(app);
        }
        accepted
    }
    pub(crate) fn desktop_accepts_scene(
        &self,
        app: AppId,
        scene: &gen_app_contract::scene::AppScene,
    ) -> bool {
        if self.desktop_windows.retiring(app) {
            return false;
        }
        scene.viewport.is_none_or(|v| {
            self.desktop_windows.viewports.iter().flatten().any(|s| {
                s.value.app == app
                    && s.value.viewport == v
                    && self
                        .desktop_windows
                        .owner
                        .get(app)
                        .is_some_and(|w| w.id() == s.value.window)
                    && scene.scroll.is_none_or(|scroll| {
                        s.scroll.is_none_or(|(wanted, _)| {
                            scroll.offset == wanted.min(scroll.maximum(v.height))
                        })
                    })
            })
        })
    }
    pub(crate) fn desktop_scene_committed(
        &mut self,
        app: AppId,
        scene: &gen_app_contract::scene::AppScene,
    ) {
        if scene.viewport.is_none() {
            return;
        }
        let offset = scene.scroll.map_or(0, |s| s.offset);
        let maximum = scene
            .scroll
            .zip(scene.viewport)
            .map_or(0, |(s, v)| s.maximum(v.height));
        self.desktop_windows
            .owner
            .scroll(app, offset as i32, maximum as i32);
        if let Some(slot) = self
            .desktop_windows
            .viewports
            .iter_mut()
            .flatten()
            .find(|s| s.value.app == app)
        {
            slot.scroll = scene.scroll.map(|s| (s.offset, false));
        }
    }
    pub(crate) fn desktop_content_offset(
        &self,
        app: AppId,
        scene: Option<&gen_app_contract::scene::AppScene>,
    ) -> i32 {
        let scroll = scene.and_then(|s| s.scroll);
        let outgoing = self.presented_app().is_some_and(|a| a.id == app)
            && scene.is_some_and(|s| {
                self.app_scene
                    .as_ref()
                    .is_some_and(|current| s.navigation.route != current.navigation.route)
            });
        scroll.map_or(0, |s| s.window_start as i32)
            - if outgoing {
                scroll.map_or(0, |s| s.offset as i32)
            } else {
                self.desktop_scroll(app)
            }
    }
    /// Explicit host capability, never inferred from display width. The mobile
    /// immersive experience is the default. A host must establish input/display
    /// support before selecting this presentation; this does not port an ISA.
    pub fn set_window_mode(&mut self, mode: Mode, now: u64) {
        if self.desktop_windows.mode == mode {
            return;
        }
        self.save_window();
        self.desktop_windows.clear();
        self.desktop_windows.mode = mode;
        self.native_routes.set_windowed(mode == Mode::Windowed);
        self.clear_application_input();
        self.keyboard.blur();
        self.navigate(Screen::Home, now);
        self.system_changed();
    }
    pub fn window_mode(&self) -> Mode {
        self.desktop_windows.mode
    }
    pub(crate) fn desktop_windows_interacting(&self) -> bool {
        self.desktop_windows.capture.is_some()
    }
    pub fn desktop_window(&self, app: AppId) -> Option<Window> {
        self.desktop_windows.owner.get(app)
    }
    pub fn desktop_window_count(&self) -> usize {
        self.desktop_windows.owner.windows().count()
    }
    /// Public geometry for host presentation, diagnostics and accessibility.
    /// No scene, title, input, route or private payload leaves this projection.
    pub fn desktop_windows(&self) -> impl Iterator<Item = Window> + '_ {
        self.desktop_windows
            .owner
            .windows()
            .filter(|_| !self.session_covered())
    }
    pub fn desktop_window_title_target(&self, window: Window) -> Rect {
        let b = rect(
            self.desktop_visual_bounds(window.app)
                .unwrap_or(window.bounds),
        );
        let minimize = self.desktop_window_controls(window)[0];
        let left = if self.handedness().mirrored() {
            minimize.x + minimize.w + 12
        } else {
            b.x + 16
        };
        let right = if self.handedness().mirrored() {
            b.x + b.w - 12
        } else {
            minimize.x - 12
        };
        Rect::new(
            left,
            b.y + if layout::desktop::ENABLED { 4 } else { 8 },
            (right - left).max(0),
            if layout::desktop::ENABLED {
                BAR - 8
            } else {
                32
            },
        )
    }
    pub fn desktop_window_resize_target(&self, window: Window) -> Rect {
        let b = rect(
            self.desktop_visual_bounds(window.app)
                .unwrap_or(window.bounds),
        );
        Rect::new(b.x + b.w - 24, b.y + b.h - 24, 24, 24)
    }
    pub(crate) fn has_desktop_windows(&self) -> bool {
        self.window_mode() == Mode::Windowed
            && self.screen == Screen::Home
            && self
                .desktop_windows
                .owner
                .windows()
                .any(|window| !window.minimized)
    }
    pub(super) fn desktop_scene_changed(
        &mut self,
        next: &gen_app_contract::scene::AppScene,
        segments: Option<&gen_app_contract::scene::segmented::SceneSet>,
    ) {
        if self.desktop_windows.focus.is_some_and(|(_, node)| {
            !super::application_segments::SceneView {
                head: next,
                set: segments,
            }
            .nodes()
            .any(|n| n.id == node)
                || self
                    .app_scene
                    .as_ref()
                    .is_none_or(|s| s.navigation.route != next.navigation.route)
        }) {
            self.desktop_windows.focus = None;
        }
        if let Some(c) = self.desktop_windows.capture.as_mut()
            && let Handle::Content(_, start) = c.handle
            && c.moved
        {
            c.handle = Handle::Content(None, start);
            return;
        }
        let stable = self.desktop_windows.capture.is_some_and(|capture| {
            let Some(previous) = self.app_scene.as_ref() else {
                return false;
            };
            if self.application_request(capture.app) != Some(capture.request)
                || previous.chrome != next.chrome
                || previous.viewport != next.viewport
                || previous.scroll != next.scroll
                || previous.navigation != next.navigation
            {
                return false;
            }
            match capture.handle {
                Handle::Content(Some(action), _) => {
                    let node = match action {
                        Action::AppEvent(
                            owner,
                            gen_app_contract::scene::AppEvent::Activate(id),
                        ) if owner == capture.app => id,
                        Action::FocusApplication(id) => id,
                        _ => return false,
                    };
                    let old = self.active_nodes().find(|n| n.id == node).copied();
                    let new = super::application_segments::SceneView {
                        head: next,
                        set: segments,
                    }
                    .nodes()
                    .find(|n| n.id == node)
                    .copied();
                    old.is_some() && old == new
                }
                Handle::Back => true,
                _ => false,
            }
        });
        if !stable
            && self.desktop_windows.capture.is_some_and(|capture| {
                matches!(capture.handle, Handle::Content(_, _) | Handle::Back)
            })
        {
            self.desktop_windows.capture = None;
        }
    }
    pub(crate) fn desktop_scroll(&self, app: AppId) -> i32 {
        self.desktop_windows.owner.get(app).map_or(0, |w| w.scroll)
    }
    fn desktop_scroll_max(&self, app: AppId) -> i32 {
        let Some(area) = self.desktop_layout(app) else {
            return 0;
        };
        if let Some((scroll, viewport)) = self
            .workspace
            .preview(app)
            .and_then(|s| s.scroll.zip(s.viewport))
        {
            return scroll.maximum(viewport.height) as i32;
        }
        self.workspace
            .preview(app)
            .into_iter()
            .flat_map(|s| self.scene_nodes(app, s))
            .map(|node| {
                let r = area.rect(node, 0);
                r.y + r.h - area.content.y - area.content.h
            })
            .max()
            .unwrap_or(0)
            .max(0)
    }
    pub(crate) fn desktop_canvas(&self) -> bool {
        self.window_mode() == Mode::Windowed
            && self.screen == Screen::Home
            && matches!(self.modal, None | Some(Modal::Application(_)))
            && !self.session_covered()
    }
    pub(crate) fn desktop_composition(&self) -> bool {
        self.desktop_canvas()
            || (layout::desktop::ENABLED
                && self.window_mode() == Mode::Windowed
                && self.screen.index().is_some()
                && matches!(self.modal, None | Some(Modal::Controls))
                && !self.session_covered())
    }
    pub(crate) fn desktop_window_animating(&self, now: u64) -> bool {
        self.desktop_windows
            .opening
            .is_some_and(|(_, start)| now < start.saturating_add(180))
    }
    pub(crate) fn desktop_window_opacity(&self, app: AppId, now: u64) -> u8 {
        let opening = self
            .desktop_windows
            .opening
            .filter(|(id, _)| *id == app)
            .map_or(255, |(_, start)| {
                if self.reduced_motion {
                    255
                } else {
                    (now.saturating_sub(start).min(180) * 255 / 180) as u8
                }
            });
        let surface = if layout::desktop::ENABLED && self.modal == Some(Modal::Controls) {
            self.progress(now) as i32
        } else {
            0
        };
        let background = 1024 - crate::navigation::reveal(surface, 0, 640);
        (u32::from(opening) * u32::from(self.transition_opacity(app, now)) * background as u32
            / (255 * 1024)) as u8
    }
    /// Public presentation readiness, shared with the real chrome hit path.
    /// It reveals no task content and is false through covers and minimization.
    pub fn desktop_window_interactive(&self, app: AppId, now: u64) -> bool {
        self.desktop_canvas()
            && self
                .desktop_windows
                .owner
                .get(app)
                .is_some_and(|w| !w.minimized)
            && (!layout::desktop::ENABLED
                || (self.desktop_apps_extent(now) == 0 && self.modal != Some(Modal::Controls)))
            && !self.transition_blocks(app, now)
            && self.desktop_window_opacity(app, now) == 255
    }
    pub fn desktop_window_controls(&self, window: Window) -> [Rect; 3] {
        let b = rect(
            self.desktop_visual_bounds(window.app)
                .unwrap_or(window.bounds),
        );
        let row = Rect::new(
            b.x + 4,
            b.y + 4,
            b.w - 8,
            if layout::desktop::ENABLED { 32 } else { 36 },
        );
        let close = layout::navigation::back(row, self.handedness());
        let maximize = layout::navigation::companion(row, self.handedness());
        let minimize = layout::navigation::companion(
            layout::navigation::title(row, self.handedness()),
            self.handedness(),
        );
        [minimize, maximize, close]
    }
    pub(crate) fn desktop_layout(&self, app: AppId) -> Option<layout::application::AppLayout> {
        let window = self.desktop_windows.owner.get(app)?;
        let b = rect(self.desktop_visual_bounds(app).unwrap_or(window.bounds));
        let back = self
            .desktop_scene(app)
            .is_some_and(|scene| scene.chrome.can_go_back);
        let content = Rect::new(
            b.x + INSET,
            b.y + BAR + if back { BACK } else { 0 },
            b.w - INSET * 2,
            b.h - BAR - INSET - if back { BACK } else { 0 },
        );
        if app == AppId::Terminal {
            return Some(layout::application::AppLayout::in_content(content));
        }
        let viewport = self.desktop_scene(app).and_then(|s| s.viewport);
        let mut area = viewport.map_or_else(
            || layout::application::AppLayout::in_window(content),
            |v| layout::application::AppLayout::responsive(content, v),
        );
        area.titlebar = back.then_some(Rect::new(b.x + INSET, b.y + BAR, b.w - INSET * 2, BACK));
        Some(area)
    }
    pub(crate) fn open_desktop_window(
        &mut self,
        id: AppId,
        origin: Rect,
        now: u64,
    ) -> Option<Effect> {
        if let Some(c) = self.catalog_item(id).and_then(|c| c.viewport) {
            let work = self.desktop_windows.owner.work_area();
            if i32::from(c.min_width) + INSET * 2 > work.width
                || i32::from(c.min_height) + BAR + INSET + BACK > work.height
            {
                self.notify(
                    "L’espace disponible ne permet pas d’ouvrir cette application.",
                    now,
                );
                return None;
            }
        }
        if self.desktop_windows.owner.get(id).is_none()
            && self.desktop_windows.owner.windows().count() == gen_desktop::windows::CAPACITY
        {
            self.notify("Fermez une fenêtre avant d’en ouvrir une autre.", now);
            return None;
        }
        let was_hidden = self
            .desktop_windows
            .owner
            .get(id)
            .is_some_and(|w| w.minimized || self.transition_blocks(id, now));
        self.cancel_transition(id);
        let from = self.screen;
        self.save_window();
        self.navigate(Screen::Home, now);
        let launcher = self.launcher_return();
        let request = self.workspace.open(id, origin)?;
        let task = self.workspace.tasks[0].as_mut()?;
        task.launcher = Some(launcher);
        task.rail_after = 0;
        let new_window = self.desktop_windows.owner.get(id).is_none();
        self.desktop_windows.owner.open(id);
        if let Some(w) = self.desktop_windows.owner.get(id) {
            let initial = if new_window && crate::layout::desktop::ENABLED {
                crate::layout::desktop::initial_window(
                    self.desktop_windows.owner.work_area(),
                    w.slot,
                )
            } else {
                w.bounds
            };
            let bounds = self.constrained_desktop_bounds(id, initial);
            self.desktop_windows.owner.constrain(id, bounds);
        }
        self.advance_desktop_shell(now);
        self.desktop_windows.opening = (new_window || was_hidden).then_some((
            id,
            now.saturating_add(if from == Screen::Home || self.reduced_motion {
                0
            } else {
                workspace::WINDOW_MS
            }),
        ));
        self.restore_task_scene(id);
        self.queue_desktop_viewport(id);
        self.modal = Some(Modal::Application(id));
        self.closing = false;
        self.workspace.motion = None;
        self.workspace.gesture = None;
        self.reconcile_open_tasks(now);
        self.system_changed();
        if id == AppId::Terminal {
            self.enter_terminal(now);
            return None;
        }
        Some(Effect::Task(gen_app_contract::tasks::TaskIntent::Open {
            app: id,
            request,
        }))
    }
    pub fn minimize_desktop_window(&mut self, app: AppId, now: u64) -> bool {
        if self.window_mode() != Mode::Windowed {
            return false;
        }
        let Some(w) = self.desktop_windows.owner.get(app) else {
            return false;
        };
        self.save_window();
        let from = self.desktop_bounds_at(app, now).unwrap_or(w.bounds);
        if !self.window_transition(
            app,
            from,
            Bounds::new(from.x, from.y + 24, from.width, from.height),
            motion::Finish::Minimize,
            now,
        ) {
            self.desktop_windows.owner.minimize(app);
        }
        self.desktop_windows.capture = None;
        self.clear_application_input();
        self.keyboard.blur();
        self.modal = None;
        self.navigate(Screen::Home, now);
        self.system_changed();
        true
    }
    pub(super) fn track_desktop_hover(&mut self, x: i32, y: i32, now: u64) {
        if !layout::desktop::ENABLED || self.desktop_windows_interacting() {
            return;
        }
        let hit = if self.desktop_canvas()
            && self.screen == Screen::Home
            && self.modal != Some(Modal::Controls)
            && !self.search_visible()
            && self.desktop_apps_extent(now) == 0
            && y >= layout::desktop::work().y
            && y < layout::desktop::work().y + layout::desktop::work().h
        {
            self.desktop_windows
                .owner
                .windows()
                .rev()
                .find(|w| !w.minimized && rect(w.bounds).inset(-8).contains(x, y))
                .and_then(|w| self.desktop_resize_edges(w, x, y).map(|e| (w.id(), e)))
        } else {
            None
        };
        if hit == self.desktop_windows.hover {
            return;
        }
        let old = self.desktop_windows.hover;
        self.desktop_windows.hover = hit;
        for id in old.into_iter().chain(hit).map(|(id, _)| id) {
            if let Some(w) = self
                .desktop_windows
                .owner
                .get(id.app)
                .filter(|w| w.id() == id)
            {
                self.mark_desktop_region(rect(w.bounds).inset(-8));
            }
        }
    }
    fn desktop_resize_edges(&self, window: Window, x: i32, y: i32) -> Option<ResizeEdges> {
        if !layout::desktop::ENABLED {
            return self
                .desktop_window_resize_target(window)
                .contains(x, y)
                .then_some(ResizeEdges(ResizeEdges::RIGHT | ResizeEdges::BOTTOM));
        }
        let b = window.bounds;
        let corner = 16;
        let mut edges = 0;
        if x < b.x + 8 || (x < b.x + corner && (y < b.y + corner || y >= b.y + b.height - corner)) {
            edges |= ResizeEdges::LEFT;
        } else if x >= b.x + b.width - 8
            || (x >= b.x + b.width - corner && (y < b.y + corner || y >= b.y + b.height - corner))
        {
            edges |= ResizeEdges::RIGHT;
        }
        if y < b.y + 8 || (y < b.y + corner && (x < b.x + corner || x >= b.x + b.width - corner)) {
            edges |= ResizeEdges::TOP;
        } else if y >= b.y + b.height - 8
            || (y >= b.y + b.height - corner && (x < b.x + corner || x >= b.x + b.width - corner))
        {
            edges |= ResizeEdges::BOTTOM;
        }
        (edges != 0).then_some(ResizeEdges(edges))
    }
    fn desktop_snap(&self, app: AppId, x: i32, y: i32) -> Option<(AppId, Placement, Bounds)> {
        if !layout::desktop::ENABLED {
            return None;
        }
        let w = self.desktop_windows.owner.work_area();
        let placement = if y <= w.y + 16 {
            Placement::Maximized
        } else if x <= w.x + 16 {
            Placement::Left
        } else if x >= w.x + w.width - 16 {
            Placement::Right
        } else {
            return None;
        };
        let half = w.width / 2;
        let b = match placement {
            Placement::Left => Bounds::new(w.x, w.y, half, w.height),
            Placement::Right => Bounds::new(w.x + half, w.y, w.width - half, w.height),
            _ => w,
        };
        let valid = self.constrained_desktop_bounds(app, b);
        (valid.width == b.width && valid.height == b.height).then_some((app, placement, b))
    }
    /// One chrome hit path for paint and capture. Pointer captures cannot cross
    /// a system cover; drag cancellation restores the original public bounds.
    #[cfg(test)]
    pub(super) fn desktop_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
    ) -> Option<Option<Effect>> {
        self.desktop_pointer_with_shell(x, y, phase, now, None)
    }
    pub(super) fn desktop_pointer_with_shell(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
        shell: Option<&Shell>,
    ) -> Option<Option<Effect>> {
        if !self.desktop_canvas()
            || (layout::desktop::ENABLED
                && (self.screen != Screen::Home
                    || self.desktop_apps_extent(now) > 0
                    || self.modal == Some(Modal::Controls)
                    || self.search_visible()))
        {
            self.desktop_windows.capture = None;
            if self.desktop_windows.preview.take().is_some() {
                self.mark_dirty();
            }
            return None;
        }
        if self.keyboard.visible() && self.desktop_windows.capture.is_none() {
            return None;
        }
        if let Some(mut capture) = self.desktop_windows.capture {
            let previous_damage = self.desktop_windows.damage;
            let previous_preview = self.desktop_windows.preview.map(|(_, _, b)| rect(b));
            let previous_bounds = self
                .desktop_windows
                .owner
                .get(capture.app)
                .map(|w| rect(w.bounds));
            if self
                .workspace
                .task(capture.app)
                .is_none_or(|task| task.request != capture.request)
            {
                self.desktop_windows.capture = None;
                return Some(None);
            }
            if phase == Phase::Cancel {
                if matches!(capture.handle, Handle::Move | Handle::Resize(_)) {
                    self.desktop_windows
                        .owner
                        .restore_geometry(capture.previous);
                    if matches!(capture.handle, Handle::Resize(_)) {
                        self.queue_desktop_viewport(capture.app);
                    }
                }
                self.desktop_windows.capture = None;
                self.desktop_windows.preview = None;
                self.system_changed();
                return Some(None);
            }
            let dx = x - capture.x;
            let dy = y - capture.y;
            capture.moved |= dx.unsigned_abs() > 12 || dy.unsigned_abs() > 12;
            self.desktop_windows.capture = Some(capture);
            match capture.handle {
                Handle::Move if matches!(phase, Phase::Move | Phase::Up) && capture.moved => {
                    if capture.previous.placement != Placement::Floating
                        && capture.origin == capture.previous.bounds
                    {
                        let restore = self
                            .desktop_windows
                            .owner
                            .restored_bounds(capture.app)
                            .unwrap_or(capture.origin);
                        let ratio = (capture.x - capture.origin.x).clamp(0, capture.origin.width);
                        capture.origin = Bounds::new(
                            capture.x - ratio * restore.width / capture.origin.width,
                            capture.y - (capture.y - capture.previous.bounds.y).min(BAR - 8),
                            restore.width,
                            restore.height,
                        );
                        self.desktop_windows.capture = Some(capture);
                        self.queue_desktop_viewport(capture.app);
                    }
                    self.desktop_windows.owner.place(
                        capture.app,
                        Bounds::new(
                            capture.origin.x + dx,
                            capture.origin.y + dy,
                            capture.origin.width,
                            capture.origin.height,
                        ),
                    );
                    if capture.previous.placement != Placement::Floating {
                        self.queue_desktop_viewport(capture.app);
                    }
                    self.desktop_windows.preview = self.desktop_snap(capture.app, x, y);
                }
                Handle::Resize(edges) if matches!(phase, Phase::Move | Phase::Up) => {
                    let work = self.desktop_windows.owner.work_area();
                    let minimum = self
                        .constrained_desktop_bounds(capture.app, Bounds::new(work.x, work.y, 1, 1));
                    let maximum = self.constrained_desktop_bounds(capture.app, work);
                    let bounds = edges.resized(
                        capture.origin,
                        dx,
                        dy,
                        (minimum.width, minimum.height),
                        (maximum.width, maximum.height),
                    );
                    self.desktop_windows.owner.place(capture.app, bounds);
                    self.clear_application_input();
                    self.keyboard.blur();
                    self.queue_desktop_viewport(capture.app);
                }
                Handle::Content(_, start)
                    if matches!(phase, Phase::Move | Phase::Up) && dy.unsigned_abs() > 12 =>
                {
                    if layout::desktop::ENABLED && capture.app == AppId::Settings {
                        self.list_scroll
                            .set_offset(start - dy, self.list_max_at(now));
                        self.system_changed();
                        if phase == Phase::Up {
                            self.desktop_windows.capture = None;
                        }
                        return Some(None);
                    }
                    let max = self.desktop_scroll_max(capture.app);
                    self.desktop_windows
                        .owner
                        .scroll(capture.app, start - dy, max);
                    self.queue_desktop_scroll(capture.app);
                }
                _ => {}
            }
            if phase == Phase::Up {
                self.desktop_windows.capture = None;
                if let Some((app, placement, _)) = self.desktop_windows.preview.take() {
                    let from = self.desktop_windows.owner.get(app).map(|w| w.bounds);
                    self.desktop_windows.owner.snap(app, placement);
                    self.queue_desktop_viewport(app);
                    if let (Some(a), Some(w)) = (from, self.desktop_windows.owner.get(app)) {
                        self.window_transition(app, a, w.bounds, motion::Finish::Resize, now);
                    }
                }
                if dx.unsigned_abs() <= 12 && dy.unsigned_abs() <= 12 {
                    match capture.handle {
                        Handle::Move if layout::desktop::ENABLED => {
                            let id = capture.previous.id();
                            if self
                                .desktop_windows
                                .title_click
                                .is_some_and(|(old, at)| old == id && now.saturating_sub(at) <= 400)
                            {
                                self.maximize_desktop(capture.app, now);
                                self.desktop_windows.title_click = None;
                            } else {
                                self.desktop_windows.title_click = Some((id, now));
                            }
                        }
                        Handle::Minimize => {
                            self.minimize_desktop_window(capture.app, now);
                        }
                        Handle::Maximize => {
                            self.maximize_desktop(capture.app, now);
                        }
                        Handle::Close => return Some(self.close_task(capture.app, now)),
                        Handle::Back => {
                            return Some(Some(Effect::AppEvent(
                                capture.app,
                                gen_app_contract::scene::AppEvent::Back,
                            )));
                        }
                        Handle::Content(Some(action), _) => {
                            let released =
                                if layout::desktop::ENABLED && capture.app == AppId::Settings {
                                    shell.and_then(|s| self.settings_hit(s, x, y, now))
                                } else {
                                    layout::application::hit(self, capture.app, x, y, now)
                                };
                            if released == Some(action) {
                                return Some(self.activate(action, now));
                            }
                        }
                        _ => {}
                    }
                }
            }
            self.system_changed();
            if matches!(capture.handle, Handle::Move | Handle::Resize(_)) && !self.animating(now) {
                self.desktop_windows.damage = previous_damage;
                if let Some(r) = previous_bounds {
                    self.desktop_windows
                        .damage
                        .add(if layout::desktop::ENABLED {
                            r.inset(-16)
                        } else {
                            r
                        });
                }
                if let Some(w) = self.desktop_windows.owner.get(capture.app) {
                    self.desktop_windows
                        .damage
                        .add(if layout::desktop::ENABLED {
                            rect(w.bounds).inset(-16)
                        } else {
                            rect(w.bounds)
                        });
                }
            }
            if layout::desktop::ENABLED
                && matches!(capture.handle, Handle::Move | Handle::Resize(_))
            {
                if let Some(r) = previous_preview {
                    self.desktop_windows.damage.add(r.inset(-2));
                }
                if let Some((_, _, b)) = self.desktop_windows.preview {
                    self.desktop_windows.damage.add(rect(b).inset(-2));
                }
            }
            return Some(None);
        }
        if phase != Phase::Down {
            return None;
        }
        let Some(window) = self.desktop_windows.owner.windows().rev().find(|w| {
            !w.minimized
                && rect(w.bounds)
                    .inset(if layout::desktop::ENABLED { -8 } else { 0 })
                    .contains(x, y)
        }) else {
            if matches!(self.modal, Some(Modal::Application(_))) {
                self.save_window();
                self.modal = None;
                self.clear_application_input();
                self.keyboard.blur();
                self.system_changed();
            }
            return None;
        };
        // The header and system overlays remain privileged and always win.
        if y < layout::HEADER_HEIGHT || !self.desktop_window_interactive(window.app, now) {
            return Some(None);
        }
        let effect = if self.presented_app().is_none_or(|app| app.id != window.app) {
            self.resume_task(window.app, None, now)
        } else {
            None
        };
        let controls = self.desktop_window_controls(window);
        let b = rect(
            self.desktop_visual_bounds(window.app)
                .unwrap_or(window.bounds),
        );
        let handle = if self
            .desktop_layout(window.app)
            .and_then(|area| area.close(self.handedness()))
            .is_some_and(|r| r.contains(x, y))
        {
            Some(Handle::Back)
        } else if controls[0].contains(x, y) {
            Some(Handle::Minimize)
        } else if controls[1].contains(x, y) {
            Some(Handle::Maximize)
        } else if controls[2].contains(x, y) {
            Some(Handle::Close)
        } else if let Some(edges) = self.desktop_resize_edges(window, x, y) {
            Some(Handle::Resize(edges))
        } else if y < b.y + BAR {
            Some(Handle::Move)
        } else {
            Some(Handle::Content(
                if layout::desktop::ENABLED && window.app == AppId::Settings {
                    shell.and_then(|s| self.settings_hit(s, x, y, now))
                } else if self.native_routes.presented() {
                    None
                } else {
                    layout::application::hit(self, window.app, x, y, now)
                },
                if layout::desktop::ENABLED && window.app == AppId::Settings {
                    self.list_scroll_offset()
                } else {
                    self.desktop_scroll(window.app)
                },
            ))
        };
        if let Some(handle) = handle {
            if !matches!(handle, Handle::Move) {
                self.desktop_windows.title_click = None;
            }
            self.desktop_windows.focus = match handle {
                Handle::Content(
                    Some(
                        Action::AppEvent(_, gen_app_contract::scene::AppEvent::Activate(node))
                        | Action::FocusApplication(node),
                    ),
                    _,
                ) => Some((window.id(), node)),
                _ => None,
            };
            self.press = None;
            self.desktop_windows.capture = Some(Capture {
                app: window.app,
                request: self
                    .workspace
                    .task(window.app)
                    .map_or(0, |task| task.request),
                handle,
                origin: window.bounds,
                previous: window,
                x,
                y,
                moved: false,
            });
            self.system_changed();
            return Some(effect);
        }
        if effect.is_some() {
            return Some(effect);
        }
        None
    }
}
