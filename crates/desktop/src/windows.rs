//! Public geometry and stacking for a windowed workspace. Scenes and private
//! pixels stay with the application/compositor owners. No timers or allocation.
use gen_app_contract::AppId;

pub const CAPACITY: usize = gen_app_contract::PRESENTATION_CAPACITY;
pub const FRAME_INSET: i32 = 8;
pub const TITLEBAR_HEIGHT: i32 = 48;
pub const DESKTOP_TITLEBAR_HEIGHT: i32 = 40;
pub const DESKTOP_HEADER_HEIGHT: i32 = 48;
pub const DESKTOP_DOCK_HEIGHT: i32 = 52;
pub const DESKTOP_DOCK_SLOT: i32 = 44;
pub const DESKTOP_DOCK_BOTTOM: i32 = 16;
pub const DESKTOP_WORK_TOP: i32 = DESKTOP_HEADER_HEIGHT + 8;
pub const DESKTOP_WORK_BOTTOM: i32 = DESKTOP_DOCK_HEIGHT + DESKTOP_DOCK_BOTTOM + 8;
pub const BACK_HEIGHT: i32 = 40;
pub const WORK_TOP: i32 = 76;
pub const WORK_BOTTOM: i32 = 168;
/// PC shell: compact shared header and dock, with safe working-area gaps.
pub const fn desktop_work_area(width: i32, height: i32) -> Bounds {
    Bounds::new(
        8,
        DESKTOP_WORK_TOP,
        width.saturating_sub(16),
        height.saturating_sub(DESKTOP_WORK_TOP + DESKTOP_WORK_BOTTOM),
    )
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PlacementPolicy {
    #[default]
    Contained,
    Desktop,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Placement {
    #[default]
    Floating,
    Maximized,
    Left,
    Right,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResizeEdges(pub u8);
impl ResizeEdges {
    pub const LEFT: u8 = 1;
    pub const RIGHT: u8 = 2;
    pub const TOP: u8 = 4;
    pub const BOTTOM: u8 = 8;
    pub const fn has(self, edge: u8) -> bool {
        self.0 & edge != 0
    }
    pub fn resized(
        self,
        origin: Bounds,
        dx: i32,
        dy: i32,
        minimum: (i32, i32),
        maximum: (i32, i32),
    ) -> Bounds {
        let w = origin
            .width
            .saturating_add(if self.has(Self::LEFT) {
                dx.saturating_neg()
            } else if self.has(Self::RIGHT) {
                dx
            } else {
                0
            })
            .clamp(minimum.0, maximum.0);
        let h = origin
            .height
            .saturating_add(if self.has(Self::TOP) {
                dy.saturating_neg()
            } else if self.has(Self::BOTTOM) {
                dy
            } else {
                0
            })
            .clamp(minimum.1, maximum.1);
        Bounds::new(
            if self.has(Self::LEFT) {
                origin.x.saturating_add(origin.width).saturating_sub(w)
            } else {
                origin.x
            },
            if self.has(Self::TOP) {
                origin.y.saturating_add(origin.height).saturating_sub(h)
            } else {
                origin.y
            },
            w,
            h,
        )
    }
}
fn fitted(bounds: Bounds, work: Bounds, policy: PlacementPolicy) -> Bounds {
    if policy == PlacementPolicy::Contained || work.height < TITLEBAR_HEIGHT {
        return bounds.fit(work);
    }
    let width = bounds.width.clamp(240.min(work.width), work.width);
    let height = bounds.height.clamp(220.min(work.height), work.height);
    let visible = 272.min(width);
    Bounds::new(
        bounds
            .x
            .clamp(work.x + visible - width, work.x + work.width - visible),
        bounds
            .y
            .clamp(work.y, work.y + work.height - DESKTOP_TITLEBAR_HEIGHT),
        width,
        height,
    )
}
/// Same public geometry used by the host compositor and package admission.
pub const fn work_area(width: i32, height: i32) -> Bounds {
    Bounds::new(
        FRAME_INSET,
        WORK_TOP,
        width.saturating_sub(FRAME_INSET * 2),
        height.saturating_sub(WORK_TOP + WORK_BOTTOM),
    )
}
/// Guaranteed client capacity, including native Back navigation. Applications
/// with a smaller declared maximum are letterboxed, never rejected for it.
pub const fn client_capacity(width: i32, height: i32) -> Option<(u16, u16)> {
    let work = work_area(width, height);
    capacity_in(work)
}
pub const fn desktop_client_capacity(width: i32, height: i32) -> Option<(u16, u16)> {
    capacity_in_chrome(desktop_work_area(width, height), DESKTOP_TITLEBAR_HEIGHT)
}
const fn capacity_in(work: Bounds) -> Option<(u16, u16)> {
    capacity_in_chrome(work, TITLEBAR_HEIGHT)
}
const fn capacity_in_chrome(work: Bounds, titlebar: i32) -> Option<(u16, u16)> {
    if !work.valid_work_area() {
        return None;
    }
    let w = work.width - FRAME_INSET * 2;
    let h = work.height - titlebar - FRAME_INSET - BACK_HEIGHT;
    if w <= 0 || h <= 0 {
        return None;
    }
    // A larger desktop does not expand the signed application viewport ABI.
    // The compositor may letterbox that bounded client inside a wider frame.
    let max_w = gen_app_contract::scene::ViewportMetrics::MAX_WIDTH as i32;
    let max_h = gen_app_contract::scene::ViewportMetrics::MAX_HEIGHT as i32;
    Some((
        if w > max_w { max_w } else { w } as u16,
        if h > max_h { max_h } else { h } as u16,
    ))
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WindowId {
    pub app: AppId,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Mode {
    #[default]
    Immersive,
    Windowed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}
impl Bounds {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x
            && y >= self.y
            && x < self.x.saturating_add(self.width)
            && y < self.y.saturating_add(self.height)
    }
    pub const fn valid_work_area(self) -> bool {
        self.x >= 0
            && self.y >= 0
            && self.width > 0
            && self.height > 0
            && self.x <= 32768
            && self.y <= 32768
            && self.width <= 32768 - self.x
            && self.height <= 32768 - self.y
    }
    pub fn fit(self, work: Self) -> Self {
        assert!(work.valid_work_area(), "validated work area");
        let width = self.width.clamp(240.min(work.width), work.width);
        let height = self.height.clamp(220.min(work.height), work.height);
        Self::new(
            self.x.clamp(work.x, work.x + work.width - width),
            self.y.clamp(work.y, work.y + work.height - height),
            width,
            height,
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Window {
    pub app: AppId,
    pub generation: u64,
    pub slot: u8,
    pub bounds: Bounds,
    pub minimized: bool,
    pub scroll: i32,
    restore: Option<Bounds>,
    pub placement: Placement,
}
impl Window {
    pub const fn id(self) -> WindowId {
        WindowId {
            app: self.app,
            generation: self.generation,
        }
    }
    pub const fn maximized(self) -> bool {
        matches!(self.placement, Placement::Maximized)
    }
}

/// Painter order is back to front. Focus is a presentation decision and never
/// grants execution, data access, a new instance or a permission to the app.
pub struct Workspace {
    windows: [Option<Window>; CAPACITY],
    work: Bounds,
    sequence: u64,
    policy: PlacementPolicy,
}
impl Workspace {
    pub const fn new(work: Bounds) -> Self {
        assert!(work.valid_work_area(), "validated work area");
        Self {
            windows: [None; CAPACITY],
            work,
            sequence: 0,
            policy: PlacementPolicy::Contained,
        }
    }
    pub const fn with_policy(mut self, policy: PlacementPolicy) -> Self {
        self.policy = policy;
        self
    }
    pub fn fitted(&self, bounds: Bounds) -> Bounds {
        fitted(bounds, self.work, self.policy)
    }
    pub fn work_area(&self) -> Bounds {
        self.work
    }
    pub fn windows(&self) -> impl DoubleEndedIterator<Item = Window> + '_ {
        self.windows.iter().flatten().copied()
    }
    pub fn get(&self, app: AppId) -> Option<Window> {
        self.windows().find(|window| window.app == app)
    }
    pub fn focused(&self) -> Option<AppId> {
        self.windows()
            .rev()
            .find(|window| !window.minimized)
            .map(|window| window.app)
    }
    pub fn hit(&self, x: i32, y: i32) -> Option<Window> {
        self.windows()
            .rev()
            .find(|window| !window.minimized && window.bounds.contains(x, y))
    }
    pub fn set_work_area(&mut self, work: Bounds) -> bool {
        if !work.valid_work_area() {
            return false;
        }
        self.work = work;
        for window in self.windows.iter_mut().flatten() {
            window.bounds = fitted(window.bounds, work, self.policy);
            if let Some(restore) = &mut window.restore {
                *restore = fitted(*restore, work, self.policy);
            }
            window.bounds = match window.placement {
                Placement::Maximized => work,
                Placement::Left => Bounds::new(work.x, work.y, work.width / 2, work.height),
                Placement::Right => Bounds::new(
                    work.x + work.width / 2,
                    work.y,
                    work.width - work.width / 2,
                    work.height,
                ),
                Placement::Floating => window.bounds,
            };
        }
        true
    }
    pub fn open(&mut self, app: AppId) -> bool {
        if self.get(app).is_some() {
            return self.focus(app);
        }
        let Some(slot) = self.windows.iter().position(Option::is_none) else {
            return false;
        };
        let Some(generation) = self.sequence.checked_add(1) else {
            return false;
        };
        self.sequence = generation;
        let image_slot = (0..CAPACITY)
            .find(|slot| {
                !self
                    .windows
                    .iter()
                    .flatten()
                    .any(|w| usize::from(w.slot) == *slot)
            })
            .expect("free presentation slot");
        let step = slot as i32 * 16;
        let bounds = Bounds::new(
            self.work.x + 12 + step,
            self.work.y + 12 + step,
            (self.work.width - 56).max(240),
            (self.work.height - 100).max(220),
        )
        .fit(self.work);
        self.windows[slot] = Some(Window {
            app,
            generation,
            slot: image_slot as u8,
            bounds,
            minimized: false,
            scroll: 0,
            restore: None,
            placement: Placement::Floating,
        });
        self.focus(app)
    }
    pub fn focus(&mut self, app: AppId) -> bool {
        let Some(index) = self
            .windows
            .iter()
            .position(|window| window.is_some_and(|w| w.app == app))
        else {
            return false;
        };
        let mut window = self.windows[index].take().expect("located window");
        window.minimized = false;
        self.windows[index..].rotate_left(1);
        let slot = self
            .windows
            .iter()
            .position(Option::is_none)
            .expect("removed slot");
        self.windows[slot] = Some(window);
        true
    }
    pub fn minimize(&mut self, app: AppId) -> bool {
        let Some(window) = self.windows.iter_mut().flatten().find(|w| w.app == app) else {
            return false;
        };
        window.minimized = true;
        true
    }
    pub fn maximize(&mut self, app: AppId) -> bool {
        let Some(window) = self.windows.iter_mut().flatten().find(|w| w.app == app) else {
            return false;
        };
        if window.maximized() {
            window.bounds = fitted(
                window.restore.take().unwrap_or(window.bounds),
                self.work,
                self.policy,
            );
            window.placement = Placement::Floating;
        } else {
            if window.restore.is_none() {
                window.restore = Some(window.bounds);
            }
            window.bounds = self.work;
            window.placement = Placement::Maximized;
        }
        true
    }
    pub fn snap(&mut self, app: AppId, placement: Placement) -> bool {
        let Some(window) = self.windows.iter_mut().flatten().find(|w| w.app == app) else {
            return false;
        };
        if window.restore.is_none() {
            window.restore = Some(window.bounds);
        }
        let half = self.work.width / 2;
        window.bounds = match placement {
            Placement::Left => Bounds::new(self.work.x, self.work.y, half, self.work.height),
            Placement::Right => Bounds::new(
                self.work.x + half,
                self.work.y,
                self.work.width - half,
                self.work.height,
            ),
            Placement::Maximized => self.work,
            Placement::Floating => window.restore.take().unwrap_or(window.bounds),
        };
        window.placement = placement;
        true
    }
    pub fn restored_bounds(&self, app: AppId) -> Option<Bounds> {
        self.get(app).map(|w| w.restore.unwrap_or(w.bounds))
    }
    pub fn place(&mut self, app: AppId, bounds: Bounds) -> bool {
        let Some(window) = self.windows.iter_mut().flatten().find(|w| w.app == app) else {
            return false;
        };
        window.bounds = fitted(bounds, self.work, self.policy);
        window.restore = None;
        window.placement = Placement::Floating;
        true
    }
    /// Enforce a host viewport constraint without turning an admitted maximize
    /// into a manual resize or discarding its restoration rectangle.
    pub fn constrain(&mut self, app: AppId, bounds: Bounds) -> bool {
        let Some(window) = self.windows.iter_mut().flatten().find(|w| w.app == app) else {
            return false;
        };
        window.bounds = fitted(bounds, self.work, self.policy);
        true
    }
    /// Restore only public geometry after a cancelled drag. The existing
    /// identity and lifecycle are retained; a snapshot cannot create a task.
    pub fn restore_geometry(&mut self, previous: Window) -> bool {
        let Some(window) = self
            .windows
            .iter_mut()
            .flatten()
            .find(|w| w.id() == previous.id())
        else {
            return false;
        };
        window.bounds = fitted(previous.bounds, self.work, self.policy);
        window.restore = previous.restore.map(|r| fitted(r, self.work, self.policy));
        window.placement = previous.placement;
        true
    }
    pub fn scroll(&mut self, app: AppId, offset: i32, maximum: i32) -> bool {
        let Some(window) = self.windows.iter_mut().flatten().find(|w| w.app == app) else {
            return false;
        };
        window.scroll = offset.clamp(0, maximum.max(0));
        true
    }
    pub fn close(&mut self, app: AppId) -> bool {
        let Some(index) = self
            .windows
            .iter()
            .position(|window| window.is_some_and(|w| w.app == app))
        else {
            return false;
        };
        self.windows[index..].rotate_left(1);
        self.windows[CAPACITY - 1] = None;
        true
    }
    pub fn clear(&mut self) {
        self.windows.fill(None);
    }
}
