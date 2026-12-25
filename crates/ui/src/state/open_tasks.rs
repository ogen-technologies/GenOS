//! Bounded Home scrolling and drag-to-dismiss share live identities with side rails.
use super::*;
use crate::navigation::{Animation, Direction, Motion};
use crate::open_tasks::{Layout, Placement};

// Two rows plus a clipped neighbor at either edge of each scrolling row.
// Reflow only needs identity and icon geometry, not target/label rectangles.
const CLOSING_CAPACITY: usize = crate::open_tasks::HOME_CAPACITY + 4;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct IconPose {
    pub app: AppId,
    pub icon: crate::Rect,
}
impl From<Placement> for IconPose {
    fn from(placement: Placement) -> Self {
        Self {
            app: placement.app,
            icon: placement.icon,
        }
    }
}
pub(crate) struct ClosingTasks {
    pub viewport: crate::Rect,
    pub placements: [Option<IconPose>; CLOSING_CAPACITY],
    pub close: crate::Rect,
    pub motion: Motion<()>,
    pub dragged: Option<Placement>,
    pub cancelled: bool,
    /// Public visibility/hover captured on release, so even a very short drag
    /// returns from its presented pose rather than jumping to a fully open X.
    feedback: (i32, i32),
}

#[derive(Clone, Copy)]
pub(crate) struct Position {
    anchor: Option<AppId>,
    index: usize,
    offset: i32,
    step: i32,
}
impl Position {
    const EMPTY: Self = Self {
        anchor: None,
        index: 0,
        offset: 0,
        step: 96,
    };
}
#[derive(Clone, Copy)]
struct Gesture {
    x: i32,
    y: i32,
    point: (i32, i32),
    captured: bool,
    closing: bool,
    hit: Option<Placement>,
    started: u64,
    hover: Motion<i32>,
}
pub(crate) struct OpenTasks {
    scroll: scroll::Scroll,
    pub(super) position: Position,
    // Signed projection progress distinguishes Applications from Widgets.
    progress: i32,
    gesture: Option<Gesture>,
    closing: Option<ClosingTasks>,
}
impl OpenTasks {
    pub const fn new() -> Self {
        Self {
            scroll: scroll::Scroll::new(),
            position: Position::EMPTY,
            progress: 0,
            gesture: None,
            closing: None,
        }
    }
}
impl UiState {
    pub(super) fn begin_open_tasks_close(&mut self, now: u64) {
        let layout = self.open_task_layout(now);
        let spec = self.navigation_spec();
        let closing = if self.screen == Screen::Home
            && layout.progress == 0
            && !self.reduced_motion
            && spec.animation != Animation::None
        {
            (layout.count > 0).then(|| {
                let close = self.launcher_layout(now).communication;
                let mut placements = [None; CLOSING_CAPACITY];
                for (slot, placement) in placements.iter_mut().zip(self.open_task_placements(now)) {
                    *slot = Some(placement.into());
                }
                ClosingTasks {
                    viewport: layout.viewport,
                    placements,
                    close,
                    motion: Motion::new((), (), Direction::Forward, spec, now),
                    dragged: None,
                    cancelled: false,
                    feedback: (0, 0),
                }
            })
        } else {
            None
        };
        self.open_tasks = OpenTasks::new();
        self.open_tasks.closing = closing;
    }
    pub(crate) fn closing_open_tasks(&self) -> Option<&ClosingTasks> {
        self.open_tasks.closing.as_ref()
    }
    fn open_task_ids(&self) -> impl Iterator<Item = AppId> + '_ {
        self.workspace
            .tasks
            .iter()
            .flatten()
            .filter(|task| task.rail_after == 0)
            .map(|task| task.id)
            .filter(|id| ![AppId::Phone, AppId::Contacts, AppId::Messages].contains(id))
    }
    pub fn open_task_count(&self) -> usize {
        self.workspace.count()
    }
    fn visible_task_count(&self) -> usize {
        self.open_task_ids().count()
    }
    pub fn open_task_app(&self, index: usize) -> Option<AppId> {
        self.workspace
            .tasks
            .get(index)
            .copied()
            .flatten()
            .map(|t| t.id)
    }
    fn visible_task_app(&self, index: usize) -> Option<AppId> {
        self.open_task_ids().nth(index)
    }
    pub fn open_task_layout(&self, now: u64) -> Layout {
        self.open_task_layout_at(self.launcher_layout(now), now)
    }
    /// The live bar and its glass leave together as search takes over. This
    /// projection also retraces an interrupted close, with no additional clock
    /// or retained pixels. Pointer ownership changes immediately in search.
    pub fn open_tasks_opacity(&self, launcher: crate::launcher_space::LauncherLayout) -> u8 {
        let search = if self.search_replaces_content() {
            launcher.search_progress
        } else {
            0
        };
        let communication =
            1024 - crate::navigation::reveal(launcher.communication_progress, 0, 512);
        let source = 1024 - crate::navigation::reveal(search, 0, 1024);
        (255 * communication * source / (1024 * 1024)) as u8
    }
    pub(crate) fn open_task_layout_at(
        &self,
        launcher: crate::launcher_space::LauncherLayout,
        now: u64,
    ) -> Layout {
        let mut layout = self.open_task_layout_for(launcher);
        if let Some(closing) = self
            .open_tasks
            .closing
            .as_ref()
            .filter(|c| c.motion.active(now))
        {
            layout = layout.with_home_reflow(closing.viewport, closing.motion.progress(now));
        }
        layout
    }
    pub fn open_task_layout_for(&self, launcher: crate::launcher_space::LauncherLayout) -> Layout {
        let mut layout = Layout::new(
            launcher.open_tasks_home,
            launcher.open_tasks_rail,
            launcher.progress,
            self.visible_task_count(),
            self.open_tasks.scroll.offset(),
        )
        .with_handedness(launcher.handedness)
        .with_reversed_rail(launcher.space == crate::launcher_space::LauncherSpace::Applications);
        if layout.anchor_progress() != self.open_tasks.progress {
            let position = self.open_tasks.position;
            if position.anchor.is_none() {
                layout.scroll = 0;
                return layout;
            }
            let index = self
                .open_task_ids()
                .position(|id| Some(id) == position.anchor)
                .unwrap_or(
                    position
                        .index
                        .min(self.visible_task_count().saturating_sub(1)),
                );
            layout.scroll = (layout.item_top(index)
                + position.offset * layout.step() / position.step.max(1))
            .clamp(0, layout.max_scroll());
        }
        layout
    }
    pub fn open_task_placements(&self, now: u64) -> impl Iterator<Item = Placement> + '_ {
        self.open_task_placements_for(self.open_task_layout(now), now)
    }
    pub fn open_task_placements_for(
        &self,
        layout: Layout,
        now: u64,
    ) -> impl Iterator<Item = Placement> + '_ {
        self.open_task_ids()
            .enumerate()
            .filter_map(move |(index, id)| {
                let p = self.task_pose(layout.item(id, index), layout, index, now);
                let visible = p.target.intersection(layout.viewport);
                (visible.w > 0 && visible.h > 0).then_some(p)
            })
    }
    pub(crate) fn open_task_pose(&self, id: AppId, layout: Layout, now: u64) -> Option<Placement> {
        let index = self.open_task_ids().position(|task| task == id)?;
        Some(self.task_pose(layout.item(id, index), layout, index, now))
    }
    fn task_pose(&self, mut p: Placement, layout: Layout, index: usize, now: u64) -> Placement {
        if let Some(a) = self
            .open_tasks
            .closing
            .as_ref()
            .filter(|a| a.motion.active(now))
        {
            let from = if a.cancelled && a.dragged.is_some_and(|d| d.app == p.app) {
                a.dragged.map(|p| p.icon)
            } else {
                a.placements
                    .iter()
                    .flatten()
                    .find(|old| old.app == p.app)
                    .map(|p| p.icon)
            };
            if let Some(from) = from {
                let from = layout.project_home_icon(from, index);
                let icon = crate::launcher_space::morph(from, p.icon, a.motion.progress(now));
                p.target.x += icon.x - p.icon.x;
                p.target.y += icon.y - p.icon.y;
                p.icon = icon;
            }
        }
        p
    }
    pub fn open_task_bounds(&self, id: AppId, now: u64) -> Option<crate::Rect> {
        self.open_task_placements(now)
            .find(|placement| placement.app == id)
            .map(|placement| placement.target)
    }
    pub fn open_task_hit(&self, x: i32, y: i32, now: u64) -> Option<AppId> {
        let layout = self.open_task_layout(now);
        self.open_task_placements(now)
            .filter(|placement| layout.hit(*placement, x, y))
            // During a row collapse touch padding can overlap. Resolve by
            // the visible icon centre, never by its old position in the list.
            .min_by_key(|placement| {
                let dx = i64::from(x) - i64::from(placement.icon.x + placement.icon.w / 2);
                let dy = i64::from(y) - i64::from(placement.icon.y + placement.icon.h / 2);
                dx * dx + dy * dy
            })
            .map(|placement| placement.app)
    }
    pub fn open_task_scroll_offset(&self) -> i32 {
        self.open_tasks.scroll.offset()
    }
    fn remember_open_task_anchor(&mut self, now: u64) {
        let layout = self.open_task_layout(now);
        if layout.scroll == 0 {
            self.open_tasks.position = Position::EMPTY;
            return;
        }
        let first = self
            .open_task_ids()
            .enumerate()
            .filter(|(index, _)| layout.item_top(*index) + layout.step() > layout.scroll)
            .min_by_key(|(index, _)| layout.item_top(*index));
        self.open_tasks.position = first.map_or(Position::EMPTY, |(index, task)| Position {
            anchor: Some(task),
            index,
            offset: layout.scroll - layout.item_top(index),
            step: layout.step(),
        });
    }
    pub(super) fn reconcile_open_tasks(&mut self, now: u64) {
        if self.open_tasks.closing.as_ref().is_some_and(|c| {
            c.dragged.map_or(self.visible_task_count() > 0, |p| {
                !c.cancelled && self.workspace.task(p.app).is_some()
            })
        }) {
            self.open_tasks.closing = None;
        }
        if self
            .open_tasks
            .gesture
            .is_some_and(|g| g.hit.is_some_and(|p| self.workspace.task(p.app).is_none()))
        {
            self.open_tasks.gesture = None;
        }
        let layout = self.open_task_layout(now);
        let position = self.open_tasks.position;
        let surviving = self
            .open_task_ids()
            .position(|id| Some(id) == position.anchor);
        let index = surviving.unwrap_or(
            position
                .index
                .min(self.visible_task_count().saturating_sub(1)),
        );
        let offset = if position.anchor.is_some() {
            layout.item_top(index) + position.offset * layout.step() / position.step.max(1)
        } else {
            0
        };
        self.open_tasks
            .scroll
            .set_offset(offset, layout.max_scroll());
        self.open_tasks.progress = layout.anchor_progress();
        if position.anchor.is_none() {
            // A list left at the top follows new MRU identities. Only a user
            // scrolled position owns an identity anchor across later changes.
            self.open_tasks.position = Position::EMPTY;
        } else if surviving.is_none() {
            self.open_tasks.position = Position {
                anchor: self.visible_task_app(index),
                index,
                offset: self.open_tasks.scroll.offset() - layout.item_top(index),
                step: layout.step(),
            };
        }
    }
    pub(super) fn restore_open_task_position(&mut self, position: Position, now: u64) {
        self.open_tasks.position = position;
        self.reconcile_open_tasks(now);
    }
    pub(super) fn advance_open_tasks(&mut self, now: u64) {
        let mut admitted = false;
        let home = self.screen == Screen::Home && self.modal.is_none();
        for task in self.workspace.tasks.iter_mut().flatten() {
            if task.rail_after != 0 && (now >= task.rail_after || home) {
                task.rail_after = 0;
                admitted = true;
            }
        }
        if admitted {
            self.reconcile_open_tasks(now);
            self.mark_dirty();
        }
        if self.open_tasks.closing.as_ref().is_some_and(|close| {
            !close.motion.active(now)
                || self.reduced_motion
                || self.navigation_spec().animation == Animation::None
                || self.screen.index().is_none()
                || (self.screen != Screen::Home && self.launcher_layout(now).progress == 1024)
                || self.session_covered()
        }) {
            self.open_tasks.closing = None;
            self.mark_dirty();
        }
        let layout = self.open_task_layout(now);
        if layout.anchor_progress() != self.open_tasks.progress {
            self.open_tasks
                .scroll
                .set_offset(layout.scroll, layout.max_scroll());
            self.open_tasks.progress = layout.anchor_progress();
            // Keep the same AppId across column changes. The first visible
            // member of its Home row is not necessarily the retained anchor.
        } else {
            let previous = self.open_tasks.scroll.offset();
            self.open_tasks.scroll.advance(now, layout.max_scroll());
            if previous != self.open_tasks.scroll.offset() {
                self.remember_open_task_anchor(now);
            }
        }
    }
    pub(super) fn open_tasks_animating(&self, now: u64) -> bool {
        self.open_tasks.scroll.animating(now)
            || self.open_tasks.gesture.is_some_and(|g| {
                g.closing && (g.hover.active(now) || now < g.started.saturating_add(160))
            })
            || self
                .open_tasks
                .closing
                .as_ref()
                .is_some_and(|c| c.motion.active(now))
    }
    pub(super) fn open_tasks_needs_frame(&self, now: u64, last: u64) -> bool {
        self.open_tasks_deadline()
            .is_some_and(|deadline| now >= deadline)
            || self.open_tasks.scroll.final_frame(now, last)
            || self.open_tasks.gesture.is_some_and(|g| {
                g.closing
                    && (g.hover.active(last) && !g.hover.active(now)
                        || last < g.started.saturating_add(160)
                            && now >= g.started.saturating_add(160))
            })
            || self
                .open_tasks
                .closing
                .as_ref()
                .is_some_and(|c| !c.motion.active(now))
    }
    pub(super) fn open_tasks_deadline(&self) -> Option<u64> {
        if self.screen_off() || self.session_covered() || self.power_visible() {
            return None;
        }
        self.workspace
            .tasks
            .iter()
            .flatten()
            .filter_map(|task| (task.rail_after != 0).then_some(task.rail_after))
            .min()
    }
    pub(super) fn open_tasks_interacting(&self) -> bool {
        self.open_tasks
            .gesture
            .is_some_and(|gesture| gesture.captured)
    }
    pub(super) fn cancel_open_task_gesture(&mut self, now: u64) {
        self.open_tasks.gesture = None;
        self.open_tasks
            .scroll
            .stop(self.open_task_layout(now).max_scroll());
    }
    /// The target is the existing communication capsule, never a resized surface.
    pub fn open_task_drop_target(&self, now: u64) -> Option<(crate::Rect, bool)> {
        let gesture = self.open_tasks.gesture.filter(|g| g.closing)?;
        let r = self.launcher_layout(now).communication;
        Some((r, r.contains(gesture.point.0, gesture.point.1)))
    }
    pub(crate) fn task_drop_feedback(&self, now: u64) -> (i32, i32) {
        if let Some(g) = self.open_tasks.gesture.filter(|g| g.closing) {
            let visibility = if self.reduced_motion {
                1024
            } else {
                super::pager::ease(now.saturating_sub(g.started), 160)
            };
            let hover = crate::launcher_space::mix(g.hover.from, g.hover.to, g.hover.progress(now));
            (visibility, hover)
        } else if let Some(c) = self
            .open_tasks
            .closing
            .as_ref()
            .filter(|c| c.dragged.is_some())
        {
            let p = 1024 - c.motion.progress(now);
            (c.feedback.0 * p / 1024, c.feedback.1 * p / 1024)
        } else {
            (0, 0)
        }
    }
    pub(crate) fn dragged_open_task(&self) -> Option<Placement> {
        let g = self.open_tasks.gesture.filter(|g| g.closing)?;
        let mut p = g.hit?;
        p.icon.x += g.point.0 - g.x;
        p.icon.y += g.point.1 - g.y;
        Some(p)
    }
    fn finish_task_drop(&mut self, gesture: Gesture, cancel: bool, now: u64) -> Option<Effect> {
        let dragged = self.dragged_open_task()?;
        let feedback = self.task_drop_feedback(now);
        let layout = self.open_task_layout(now);
        let target = self.launcher_layout(now).communication;
        let accepted = !cancel
            && target.contains(gesture.point.0, gesture.point.1)
            && self.workspace.task(dragged.app).is_some();
        let mut placements = [None; CLOSING_CAPACITY];
        for (slot, p) in placements.iter_mut().zip(self.open_task_placements(now)) {
            *slot = Some(p.into());
        }
        self.open_tasks.gesture = None;
        let effect = if accepted {
            self.close_task(dragged.app, now)
        } else {
            None
        };
        let spec = self.navigation_spec();
        if !self.reduced_motion && spec.animation != Animation::None {
            self.open_tasks.closing = Some(ClosingTasks {
                viewport: layout.viewport,
                placements,
                close: target,
                motion: Motion::new((), (), Direction::Forward, spec, now),
                dragged: Some(dragged),
                cancelled: !accepted,
                feedback,
            });
        }
        self.mark_dirty();
        effect
    }
    pub(super) fn open_tasks_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
    ) -> Option<Option<Effect>> {
        if self.modal.is_some()
            || self.screen.index().is_none()
            || self.search_replaces_content()
            || self.window_compositing()
            || self.session_covered()
        {
            self.open_tasks.gesture = None;
            return None;
        }
        let observed = self.motion_time(now);
        let layout = self.open_task_layout(now);
        let home = layout.progress == 0;
        let hand = self.handedness();
        let coordinate = |x, y| if home { hand.direction(x) } else { y };
        let axis = coordinate(x, y);
        if phase == Phase::Down {
            self.open_tasks.gesture = None;
            if layout.count == 0 || !layout.viewport.contains(x, y) {
                return None;
            }
            let hit = self
                .open_task_placements(now)
                .find(|p| layout.hit(*p, x, y));
            if layout.max_scroll() == 0 && (!home || hit.is_none()) {
                return None;
            }
            self.advance_open_tasks(now);
            self.open_tasks.scroll.stop(layout.max_scroll());
            self.open_tasks.scroll.begin(axis, observed);
            self.open_tasks.gesture = Some(Gesture {
                x,
                y,
                point: (x, y),
                captured: false,
                closing: false,
                hit,
                started: now,
                hover: Motion::new(0, 0, Direction::Forward, self.navigation_spec(), now),
            });
            return None;
        }
        let mut g = self.open_tasks.gesture?;
        let dx = x.saturating_sub(g.x);
        let dy = y.saturating_sub(g.y);
        if !g.captured {
            if phase == Phase::Cancel {
                self.open_tasks.gesture = None;
                return None;
            }
            let closing = home && g.hit.is_some() && dy > 14 && dy > dx.abs();
            let scrolling = layout.max_scroll() > 0
                && if home {
                    dx.abs() > 14 && dx.abs() >= dy.abs()
                } else {
                    dy.abs() > 14 && dy.abs() > dx.abs()
                };
            if closing || scrolling {
                g.captured = true;
                g.closing = closing;
                g.started = now;
                self.press = None;
                self.drag = None;
                self.keyboard.cancel();
            } else {
                if phase == Phase::Up || dx.abs().max(dy.abs()) > 14 {
                    self.open_tasks.gesture = None;
                }
                return None;
            }
        }
        if phase != Phase::Cancel {
            g.point = (x, y);
        }
        self.open_tasks.gesture = Some(g);
        if g.closing {
            let target = self.launcher_layout(now).communication;
            let hover = if target.contains(g.point.0, g.point.1) {
                1024
            } else {
                0
            };
            if g.hover.to != hover {
                let current =
                    crate::launcher_space::mix(g.hover.from, g.hover.to, g.hover.progress(now));
                g.hover = Motion::new(
                    if self.reduced_motion { hover } else { current },
                    hover,
                    Direction::Forward,
                    self.navigation_spec(),
                    now,
                );
                self.open_tasks.gesture = Some(g);
            }
            if matches!(phase, Phase::Up | Phase::Cancel) {
                return Some(self.finish_task_drop(g, phase == Phase::Cancel, now));
            }
        } else {
            match phase {
                Phase::Move => self
                    .open_tasks
                    .scroll
                    .track(axis, observed, layout.max_scroll()),
                Phase::Up | Phase::Cancel => {
                    let final_axis = if phase == Phase::Cancel {
                        coordinate(g.point.0, g.point.1)
                    } else {
                        axis
                    };
                    self.open_tasks.scroll.release_at_sampled(
                        final_axis,
                        observed,
                        now,
                        self.reduced_motion,
                        phase == Phase::Cancel,
                        layout.max_scroll(),
                    );
                    if home {
                        self.open_tasks.scroll.settle_to(
                            layout.snap_scroll(self.open_tasks.scroll.destination()),
                            layout.max_scroll(),
                            now,
                            self.reduced_motion,
                        );
                    }
                    self.open_tasks.gesture = None;
                }
                Phase::Down => {}
            }
            self.remember_open_task_anchor(now);
        }
        self.mark_dirty();
        Some(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn row_collapse_and_page_motion_compose_from_the_same_visible_home_pose() {
        for hand in gen_desktop::Handedness::ALL {
            let mut ui = home();
            let template = ui.workspace.tasks.iter().flatten().next().copied().unwrap();
            ui.workspace.tasks.fill(None);
            for (index, slot) in ui.workspace.tasks[..7].iter_mut().enumerate() {
                let mut task = template;
                task.id = AppId([80 + index as u8; 32]);
                *slot = Some(task);
            }
            ui.set_handedness(hand, 900);
            let item = ui.open_task_placements(1000).last().unwrap();
            let (x, y) = (item.icon.x + item.icon.w / 2, item.icon.y + item.icon.h / 2);
            let close = ui.launcher_layout(1000).communication;
            let (tx, ty) = (close.x + close.w / 2, close.y + close.h / 2);
            ui.open_tasks_pointer(x, y, Phase::Down, 1000);
            ui.open_tasks_pointer(tx, ty, Phase::Move, 1040);
            assert!(matches!(
                ui.open_tasks_pointer(tx, ty, Phase::Up, 1080),
                Some(Some(Effect::Task(_)))
            ));
            assert_eq!(ui.visible_task_count(), 6);
            let source = ui.open_task_layout(1080);
            assert_eq!(source.surface_bounds().h, 152);
            let survivor = ui.open_task_placements(1080).next().unwrap();
            for direction in [-1, 1] {
                let launcher = crate::launcher_space::LauncherLayout::new(1024 + direction, 0)
                    .with_handedness(hand);
                let next = ui.open_task_layout_at(launcher, 1080);
                assert!((next.surface_bounds().h - source.surface_bounds().h).abs() <= 1);
                assert!(next.hit(
                    ui.open_task_pose(survivor.app, next, 1080).unwrap(),
                    survivor.icon.x + 26,
                    survivor.icon.y + 26
                ));
                assert_eq!(ui.open_task_placements_for(next, 1080).count(), 6);
            }
            ui.navigate(Screen::Applications, 1080);
            ui.advance_open_tasks(1080);
            assert!(
                ui.closing_open_tasks().is_some(),
                "the target route cannot discard the source pose"
            );
            for now in (1080..=1400).step_by(16) {
                ui.advance_open_tasks(now);
                let height = ui.open_task_layout(now).surface_bounds().h;
                assert!((80..=152).contains(&height));
            }
            assert!(ui.closing_open_tasks().is_none());
        }
    }
    fn home() -> UiState {
        let shell = Shell::new();
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.activate(Action::ReducedMotion, 0);
        for id in [AppId::Notes, AppId::Contacts, AppId::Phone] {
            ui.activate(Action::Launch(id), 10);
            ui.close(11);
        }
        ui.navigate(Screen::Home, 20);
        ui.activate(Action::ReducedMotion, 30);
        ui.advance(900);
        ui.presented(900);
        ui
    }
    #[test]
    fn wide_home_closure_retains_both_clipped_neighbors_of_each_row() {
        extern crate std;
        for handedness in gen_desktop::Handedness::ALL {
            let mut ui = home();
            let template = ui.workspace.tasks.iter().flatten().next().copied().unwrap();
            ui.workspace.tasks.fill(None);
            // Two complete pages keep a neighbor on both edges of both rows.
            for (index, slot) in ui.workspace.tasks[..24].iter_mut().enumerate() {
                let mut task = template;
                task.id = AppId([80 + index as u8; 32]);
                *slot = Some(task);
            }
            ui.set_handedness(handedness, 900);
            let limit = ui.open_task_layout(1000).max_scroll();
            ui.open_tasks.scroll.set_offset(70, limit);
            let expected: std::vec::Vec<_> =
                ui.open_task_placements(1000).map(IconPose::from).collect();
            assert_eq!(expected.len(), CLOSING_CAPACITY);
            ui.begin_open_tasks_close(1000);
            let retained: std::vec::Vec<_> = ui
                .closing_open_tasks()
                .unwrap()
                .placements
                .iter()
                .flatten()
                .copied()
                .collect();
            assert_eq!(retained, expected, "no edge icon vanishes during reflow");
        }
    }
    #[test]
    fn closing_keeps_only_bounded_public_poses_and_expires_at_the_exact_deadline() {
        extern crate std;
        let bytes = core::mem::size_of::<ClosingTasks>();
        std::println!(
            "CLOSING_TASKS_METADATA bytes={bytes} ui={} layout={}",
            core::mem::size_of::<UiState>(),
            core::mem::size_of::<Layout>()
        );
        assert!(bytes <= 1280);
        let mut ui = home();
        let before: std::vec::Vec<_> = ui.open_task_placements(1000).collect();
        assert!(matches!(
            ui.activate(Action::CloseTasks, 1000),
            Some(Effect::Task(_))
        ));
        assert_eq!(ui.open_task_count(), 0);
        let close = ui.closing_open_tasks().unwrap();
        assert_eq!(
            close
                .placements
                .iter()
                .flatten()
                .copied()
                .collect::<std::vec::Vec<_>>(),
            before
                .into_iter()
                .map(IconPose::from)
                .collect::<std::vec::Vec<_>>()
        );
        assert_eq!(close.motion.progress(1000), 0);
        assert!(ui.open_tasks_animating(1001));
        let deadline = 1000 + u64::from(close.motion.spec.duration_ms());
        ui.advance_open_tasks(deadline - 1);
        assert!(ui.closing_open_tasks().is_some());
        assert!(ui.open_tasks_needs_frame(deadline, deadline - 1));
        ui.advance_open_tasks(deadline);
        assert!(ui.closing_open_tasks().is_none());
        assert!(!ui.open_tasks_animating(deadline));
        assert!(!ui.open_tasks_needs_frame(deadline + 1, deadline));
        assert_eq!(ui.activate(Action::CloseTasks, deadline + 1), None);
    }
    #[test]
    fn closing_is_cancelled_on_reopen_lock_or_reduced_motion() {
        for interruption in 0..3 {
            let mut ui = home();
            if interruption == 2 {
                ui.activate(Action::ReducedMotion, 990);
            }
            ui.activate(Action::CloseTasks, 1000);
            if interruption == 2 {
                assert!(ui.closing_open_tasks().is_none());
                continue;
            }
            assert!(ui.closing_open_tasks().is_some());
            if interruption == 0 {
                ui.activate(Action::Launch(AppId::Notes), 1020);
            } else {
                ui.clear_private_view(1020);
            }
            assert!(ui.closing_open_tasks().is_none());
        }
    }
    #[test]
    fn quick_drop_and_cancel_restore_the_actual_feedback_pose_without_a_jump() {
        for hand in gen_desktop::Handedness::ALL {
            for cancel in [false, true] {
                let mut ui = home();
                ui.set_handedness(hand, 900);
                let icon = ui.open_task_placements(1000).next().unwrap().icon;
                let (x, y) = (icon.x + icon.w / 2, icon.y + icon.h / 2);
                ui.open_tasks_pointer(x, y, Phase::Down, 1000);
                ui.open_tasks_pointer(x, y + 24, Phase::Move, 1020);
                let target = ui.launcher_layout(1060).communication;
                let (tx, ty) = (target.x + target.w / 2, target.y + target.h / 2);
                ui.open_tasks_pointer(tx, ty, Phase::Move, 1060);
                let before = ui.task_drop_feedback(1075);
                assert!(before.0 > 0 && before.0 < 1024);
                assert!(before.1 > 0 && before.1 < 1024);
                ui.open_tasks_pointer(tx, ty, if cancel { Phase::Cancel } else { Phase::Up }, 1075);
                assert_eq!(
                    ui.task_drop_feedback(1075),
                    before,
                    "release retains both poses"
                );
                let mut previous = before;
                for now in 1076..=1400 {
                    let current = ui.task_drop_feedback(now);
                    assert!(current.0 <= previous.0 && current.1 <= previous.1);
                    previous = current;
                }
                assert_eq!(previous, (0, 0));
                ui.advance_open_tasks(1400);
                assert!(!ui.open_tasks_animating(1400));
            }
        }
    }
}
