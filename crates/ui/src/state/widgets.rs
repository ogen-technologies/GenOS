//! Widget viewport lifecycle; the board owns layout, Scroll owns motion.
use super::*;
use gen_desktop::widgets::{CAPACITY, Plan};

#[derive(Clone, Copy)]
struct WidgetDrag {
    slot: usize,
    revision: u64,
    base: Plan,
    candidate: Plan,
    scroll_origin: i32,
    grab: (i32, i32),
    start: crate::Rect,
    resizing: bool,
    target: u8,
    group: Option<usize>,
    hover: Option<usize>,
    hover_since: u64,
}
#[derive(Clone, Copy)]
struct Reflow {
    from: [crate::Rect; CAPACITY],
    to: [crate::Rect; CAPACITY],
    started: u64,
}
impl Reflow {
    fn rect(self, slot: usize, now: u64) -> crate::Rect {
        let p = crate::navigation::reveal(now.saturating_sub(self.started).min(180) as i32, 0, 180);
        crate::launcher_space::morph(self.from[slot], self.to[slot], p)
    }
}
#[derive(Clone, Copy)]
struct StackSwipe {
    slot: usize,
    x: i32,
    y: i32,
    dx: i32,
    origin: i32,
    captured: bool,
}
#[derive(Clone, Copy)]
struct StackMotion {
    from: usize,
    to: usize,
    direction: i32,
    offset: i32,
    started: u64,
}
pub(crate) struct WidgetEdit {
    drag: Option<WidgetDrag>,
    reflow: Option<Reflow>,
    plan: Option<Plan>,
    projected: bool,
    selected: [u8; CAPACITY],
    swipe: Option<StackSwipe>,
    motion: Option<StackMotion>,
    origin: Option<(usize, crate::Rect)>,
}
impl WidgetEdit {
    pub const fn new() -> Self {
        Self {
            drag: None,
            reflow: None,
            plan: None,
            projected: false,
            selected: [u8::MAX; CAPACITY],
            swipe: None,
            motion: None,
            origin: None,
        }
    }
}

impl UiState {
    pub(super) fn cancel_widget_edit(&mut self) {
        if let Some(drag) = self.widget_edit.drag.take() {
            self.widget_scroll
                .set_offset(drag.scroll_origin, self.widget_scroll_max());
            self.press = None;
        }
        if self.widget_dragging() {
            self.drag = None;
        }
        self.widget_edit.reflow = None;
        self.widget_edit.plan = None;
        self.widget_edit.swipe = None;
        self.widget_edit.motion = None;
        self.widget_edit.origin = None;
    }
    fn return_widget_gesture(&mut self, now: u64) {
        let animate = !self.reduced_motion && self.widget_edit_visible();
        let mut from = core::array::from_fn(|slot| {
            self.widget_rect(slot, now)
                .unwrap_or(crate::Rect::new(0, 0, 0, 0))
        });
        self.cancel_widget_edit();
        if animate {
            for r in &mut from {
                r.y += self.widget_scroll_offset();
            }
            self.advance_widget_reflow(now);
            let l = self.launcher_layout(now);
            let plan = self.widget_plan();
            let to = core::array::from_fn(|slot| {
                plan.items[slot].map_or(crate::Rect::new(0, 0, 0, 0), |w| {
                    l.widget_sized(w.cell, w.span, w.height, 0)
                })
            });
            self.widget_edit.reflow = Some(Reflow {
                from,
                to,
                started: now,
            });
        }
        self.mark_dirty();
    }
    fn widget_edit_visible(&self) -> bool {
        self.widget_surface_uncovered() && !self.home_search_visible() && !self.session_covered()
    }
    pub(crate) fn widget_plan(&self) -> Plan {
        self.widget_edit
            .drag
            .map_or_else(|| self.desktop.widgets().plan(), |d| d.candidate)
    }
    /// Actual composed rectangle, including a captured drag or neighbor reflow.
    pub fn widget_rect(&self, slot: usize, now: u64) -> Option<crate::Rect> {
        let plan = self.widget_plan();
        let w = plan.items.get(slot).copied().flatten()?;
        let editing = self.editing() && self.widget_edit_visible();
        let cell = layout::widgets::cells(&plan)[slot];
        if cell == u8::MAX {
            return None;
        }
        let scroll = self
            .search_source_scroll()
            .unwrap_or(self.widget_scroll_offset());
        let mut r = self
            .launcher_layout(now)
            .widget_sized(cell, w.span, w.height, scroll);
        if let Some(d) = self.widget_edit.drag.filter(|d| d.slot == slot)
            && let Some(pointer) = self.drag
        {
            if d.resizing {
                let step = self.launcher_layout(now).widget_step();
                let column_step = self.launcher_layout(now).widget_column_step();
                let width = (pointer.x - d.start.x - d.grab.0)
                    .clamp(column_step - 12, column_step * 4 - 12);
                let top = d.start.y + d.scroll_origin - scroll;
                let height = (pointer.y - top - d.grab.1).clamp(step - 12, step * 2 - 12);
                let area = self.launcher_layout(now).content;
                return Some(crate::Rect::new(
                    d.start.x.min(area.x + area.w - width),
                    top,
                    width,
                    height,
                ));
            }
            r.x = pointer.x - d.grab.0;
            r.y = pointer.y - d.grab.1;
            return Some(r);
        }
        if let Some(motion) = self.widget_edit.reflow.filter(|_| editing) {
            r = motion.rect(slot, now);
            r.y -= scroll;
        }
        if editing && !self.widget_dragging() {
            let (x, y) = self.edit_offset(slot as u32, now);
            let gain = self.widget_edit.reflow.map_or(1024, |m| {
                super::pager::ease(now.saturating_sub(m.started + 180), 120)
            });
            r.x += x * gain / 1024;
            r.y += y * gain / 1024;
        }
        Some(r)
    }
    pub(crate) fn widget_stack_front(&self, slot: usize) -> bool {
        let plan = self.widget_plan();
        let Some(leader) = plan.leader(slot) else {
            return false;
        };
        let chosen = usize::from(self.widget_edit.selected[leader]);
        slot == if plan.leader(chosen) == Some(leader) {
            chosen
        } else {
            leader
        }
    }
    pub(crate) fn widget_stack_members(&self, slot: usize) -> usize {
        self.widget_plan().members(slot).count()
    }
    pub(crate) fn widget_stack_pose(&self, slot: usize, now: u64) -> Option<(i32, u8)> {
        let width = self.widget_rect(slot, now)?.w;
        if let Some(s) = self.widget_edit.swipe.filter(|s| s.captured) {
            let plan = self.widget_plan();
            let count = plan.members(s.slot).count();
            let rank = plan.members(s.slot).position(|i| i == s.slot).unwrap_or(0);
            let direction = if s.dx < 0 { 1 } else { -1 };
            let next = (rank as i32 + direction).rem_euclid(count as i32) as usize;
            let target = plan.members(s.slot).nth(next)?;
            let dx = s.dx.clamp(-width, width);
            if slot == s.slot {
                return Some((dx, 255));
            }
            if slot == target {
                return Some((dx + direction * width, 255));
            }
        }
        if let Some(m) = self
            .widget_edit
            .motion
            .filter(|m| now < m.started + 220 && !self.reduced_motion)
        {
            let p = super::pager::ease(now.saturating_sub(m.started), 220);
            let end = if m.from == m.to {
                0
            } else {
                -m.direction * width
            };
            let dx = crate::launcher_space::mix(m.offset, end, p);
            if slot == m.from {
                return Some((dx, 255));
            }
            if slot == m.to {
                return Some((dx + m.direction * width, 255));
            }
            if m.from == m.to {
                let plan = self.widget_plan();
                let count = plan.members(m.from).count();
                let rank = plan.members(m.from).position(|i| i == m.from).unwrap_or(0);
                let direction = if m.offset < 0 { 1 } else { -1 };
                let next = (rank as i32 + direction).rem_euclid(count as i32) as usize;
                if plan.members(m.from).nth(next) == Some(slot) {
                    return Some((dx + direction * width, 255));
                }
            }
        }
        self.widget_stack_front(slot).then_some((0, 255))
    }
    fn stack_pointer(&mut self, x: i32, y: i32, phase: Phase, now: u64) -> bool {
        if !self.widget_edit_visible() || self.editing() {
            self.widget_edit.swipe = None;
            return false;
        }
        if phase == Phase::Down {
            self.widget_edit.swipe = (0..CAPACITY)
                .find(|i| {
                    self.widget_stack_front(*i)
                        && self.widget_stack_members(*i) > 1
                        && self.widget_rect(*i, now).is_some_and(|r| r.contains(x, y))
                })
                .map(|slot| StackSwipe {
                    slot,
                    x,
                    y,
                    dx: 0,
                    origin: self.widget_stack_pose(slot, now).map_or(0, |p| p.0),
                    captured: false,
                });
            return false;
        }
        let Some(mut swipe) = self.widget_edit.swipe else {
            return false;
        };
        let dx = x - swipe.x;
        let dy = y - swipe.y;
        if !swipe.captured && (dx.abs() > 12 || dy.abs() > 12) {
            if dx.abs() * 5 > dy.abs() * 6 {
                swipe.captured = true;
                self.widget_edit.motion = None;
                self.press = None;
            } else {
                self.widget_edit.swipe = None;
                return false;
            }
        }
        let dx = dx + swipe.origin;
        swipe.dx = dx;
        self.widget_edit.swipe = Some(swipe);
        if matches!(phase, Phase::Up | Phase::Cancel) {
            self.widget_edit.swipe = None;
            if phase == Phase::Up && swipe.captured && dx.abs() > 30 {
                let plan = self.widget_plan();
                let count = plan.members(swipe.slot).count();
                let rank = plan
                    .members(swipe.slot)
                    .position(|s| s == swipe.slot)
                    .unwrap_or(0);
                let next = if dx < 0 {
                    (rank + 1) % count
                } else {
                    (rank + count - 1) % count
                };
                let to = plan.members(swipe.slot).nth(next).unwrap_or(swipe.slot);
                let leader = plan.leader(swipe.slot).unwrap_or(swipe.slot);
                self.widget_edit.selected[leader] = to as u8;
                self.widget_edit.motion = Some(StackMotion {
                    from: swipe.slot,
                    to,
                    direction: if dx < 0 { 1 } else { -1 },
                    offset: dx.clamp(
                        -self.widget_rect(swipe.slot, now).map_or(1, |r| r.w),
                        self.widget_rect(swipe.slot, now).map_or(1, |r| r.w),
                    ),
                    started: now,
                });
            } else if swipe.captured {
                self.widget_edit.motion = Some(StackMotion {
                    from: swipe.slot,
                    to: swipe.slot,
                    direction: 1,
                    offset: dx,
                    started: now,
                });
            }
        }
        if swipe.captured {
            self.mark_dirty();
        }
        swipe.captured
    }
    pub fn widget_add_rect(&self, now: u64) -> Option<crate::Rect> {
        (self.editing() && self.widget_edit_visible())
            .then(|| layout::widgets::add(self.launcher_layout(now)))
    }
    pub(crate) fn widget_group_target(&self) -> Option<usize> {
        self.widget_edit.drag.and_then(|d| d.group)
    }
    pub fn widget_resize_handle(&self, slot: usize, now: u64) -> Option<crate::Rect> {
        (self.editing() && self.widget_edit_visible() && self.widget_stack_front(slot))
            .then(|| {
                self.widget_rect(slot, now).map(|r| {
                    layout::widgets::resize(r)
                        .intersection(self.launcher_layout(now).widgets_viewport())
                })
            })
            .flatten()
            .filter(|r| r.w > 0 && r.h > 0)
    }
    pub(crate) fn widget_resizing(&self) -> bool {
        self.widget_edit.drag.is_some_and(|d| d.resizing)
    }
    pub fn widget_done_rect(&self, now: u64) -> Option<crate::Rect> {
        (self.editing() && self.widget_edit_visible())
            .then(|| layout::widgets::done(self.launcher_layout(now)))
    }
    pub(crate) fn widget_hit(&self, x: i32, y: i32, now: u64) -> Option<Action> {
        if !self.widget_surface_uncovered()
            || self.search_replaces_content()
            || self.session_covered()
        {
            return None;
        }
        let l = self.launcher_layout(now);
        if self.widget_done_rect(now).is_some_and(|r| r.contains(x, y)) {
            return Some(Action::Orbit(orbit::OrbitAction::Done));
        }
        if self.widget_add_rect(now).is_some_and(|r| r.contains(x, y)) {
            return Some(Action::Open(Modal::WidgetEditor(None)));
        }
        if !l.widgets_viewport().contains(x, y) {
            return None;
        }
        for slot in 0..CAPACITY {
            if !self.widget_stack_front(slot) {
                continue;
            }
            let Some(r) = self.widget_rect(slot, now) else {
                continue;
            };
            if self.editing() && layout::widgets::resize(r).contains(x, y) {
                return Some(Action::ResizeWidget(slot));
            }
            if self.editing()
                && layout::widgets::remove(r, self.desktop.handedness()).contains(x, y)
            {
                return Some(Action::RemoveWidgetAt(slot));
            }
            if r.contains(x, y) {
                return Some(Action::EditWidget(slot));
            }
        }
        None
    }
    pub(crate) fn remove_widget_at(&mut self, slot: usize, now: u64) {
        if !self.widget_edit_visible() || !self.editing() {
            return;
        }
        self.cancel_widget_edit();
        if self.desktop.update_widget(slot, None).is_ok() {
            self.widget_scroll.stop(self.widget_scroll_max());
            self.system_changed();
        } else {
            self.notify("Ce widget n’est plus disponible.", now);
        }
    }
    pub(super) fn widget_hold_pending(&self, now: u64) -> bool {
        self.widget_edit_visible()
            && self.press.is_some_and(|p| {
                !p.moved
                    && !p.held
                    && p.axis == Axis::Pending
                    && self.drag.is_none()
                    && matches!(p.action, None | Some(Action::EditWidget(_)))
                    && self
                        .launcher_layout(now)
                        .widgets_viewport()
                        .contains(p.x, p.y)
                    && now.saturating_sub(p.started) >= 450
            })
    }
    pub(super) fn begin_widget_hold(&mut self, now: u64) -> bool {
        if !self.widget_hold_pending(now) {
            return false;
        }
        let mut press = self.press.expect("checked widget hold");
        let source = if let Some(Action::EditWidget(slot)) = press.action {
            self.widget_rect(slot, now).map(|r| (slot, r))
        } else {
            None
        };
        self.begin_edit(now);
        press.held = true;
        self.press = Some(press);
        if let Some((slot, rect)) = source {
            self.start_widget_drag(slot, rect, press, now);
        }
        self.advance_widget_reflow(now);
        self.mark_dirty();
        true
    }
    fn start_widget_drag(&mut self, slot: usize, rect: crate::Rect, mut press: Press, now: u64) {
        let rect = self
            .widget_edit
            .origin
            .filter(|(i, _)| *i == slot)
            .map_or(rect, |(_, r)| r);
        let base = self.desktop.widgets().plan();
        if base.items.get(slot).is_none_or(Option::is_none) {
            return;
        }
        let target = layout::widgets::cells(&base)[slot];
        let resizing = matches!(press.action, Some(Action::ResizeWidget(_)));
        self.widget_edit.drag = Some(WidgetDrag {
            slot,
            revision: self.desktop.revision(),
            base,
            candidate: base,
            scroll_origin: self.widget_scroll_offset(),
            grab: (
                press.x - rect.x - if resizing { rect.w } else { 0 },
                press.y - rect.y - if resizing { rect.h } else { 0 },
            ),
            start: rect,
            resizing,
            target,
            group: None,
            hover: None,
            hover_since: now,
        });
        press.held = true;
        press.moved = true;
        self.press = Some(press);
        self.drag = Some(Drag {
            item: DragItem::Widget(slot),
            x: press.last_x,
            y: press.last_y,
        });
        self.widget_drag_tick = now;
        self.widget_scroll.stop(self.widget_scroll_max());
        self.mark_dirty();
    }
    fn widget_drag_current(&self) -> bool {
        self.widget_edit.drag.is_some_and(|d| {
            d.revision == self.desktop.revision() && d.base == self.desktop.widgets().plan()
        })
    }
    fn update_widget_drag(&mut self, x: i32, y: i32, now: u64) {
        let Some(mut drag) = self.widget_edit.drag else {
            return;
        };
        let moved = self.drag.is_some_and(|p| p.x != x || p.y != y);
        let previous = drag.candidate;
        let previous_group = drag.group;
        if let Some(pointer) = &mut self.drag {
            pointer.x = x;
            pointer.y = y;
        }
        let l = self.launcher_layout(now);
        if drag.resizing {
            let Some(r) = self.widget_rect(drag.slot, now) else {
                return;
            };
            let current = drag.candidate.items[drag.slot].expect("captured widget");
            let select = |sizes: &[u8], extent: i32, previous: u8, step: i32| {
                let distance = |size: u8| (extent + 12 - i32::from(size) * step).abs();
                let next = sizes
                    .iter()
                    .copied()
                    .min_by_key(|size| distance(*size))
                    .unwrap_or(previous);
                if distance(next) + 12 < distance(previous) {
                    next
                } else {
                    previous
                }
            };
            let span = select(&[1, 2, 4], r.w, current.span, l.widget_column_step());
            let height = select(&[1, 2], r.h, current.height, l.widget_step());
            if (span, height) != (current.span, current.height) {
                let w = drag.base.items[drag.slot].expect("captured widget");
                let physical = if l.handedness.mirrored() {
                    4 - w.cell % 4 - w.span
                } else {
                    w.cell % 4
                };
                let physical = physical.min(4 - span);
                let column = if l.handedness.mirrored() {
                    4 - physical - span
                } else {
                    physical
                };
                let cell = w.cell / 4 * 4 + column;
                if let Ok(candidate) = self
                    .desktop
                    .widgets()
                    .arrangement(drag.slot, cell, span, height)
                {
                    drag.candidate = candidate;
                    drag.target = cell;
                }
            }
            self.widget_edit.drag = Some(drag);
            if moved || previous != drag.candidate {
                self.mark_dirty();
            }
            return;
        }
        // Use the held card centre for grouping, its top-leading cell for
        // insertion. Pointer coordinates alone jump a half-card at the edges.
        let w = drag.base.items[drag.slot].expect("captured widget");
        let rect = l.widget_sized(w.cell, w.span, w.height, self.widget_scroll_offset());
        let left = x - drag.grab.0;
        let top = y - drag.grab.1;
        let anchor_x = if l.handedness.mirrored() {
            left + rect.w - l.widget_column_step() / 2
        } else {
            left + l.widget_column_step() / 2
        };
        let cell = layout::widgets::retained_drag_cell(
            l,
            self.widget_scroll_offset(),
            anchor_x,
            top + l.widget_step() / 2,
            drag.target,
        );
        let cx = left + rect.w / 2;
        let cy = top + rect.h / 2;
        let hover = drag.base.items.iter().enumerate().find_map(|(slot, item)| {
            let other = (*item)?;
            if drag.base.leader(slot) != Some(slot) || drag.base.leader(drag.slot) == Some(slot) {
                return None;
            }
            let r = l.widget_sized(
                other.cell,
                other.span,
                other.height,
                self.widget_scroll_offset(),
            );
            ((cx - r.x - r.w / 2).abs() <= (r.w / 6).clamp(12, 28)
                && (cy - r.y - r.h / 2).abs() <= (r.h / 6).clamp(12, 28))
            .then_some(slot)
        });
        if drag.hover != hover {
            drag.hover = hover;
            drag.hover_since = now;
        }
        drag.group = hover.filter(|_| now.saturating_sub(drag.hover_since) >= 360);
        if drag.group.is_some() {
            // Keep the target still beneath the finger until the actual drop.
            drag.candidate = drag.base;
        } else if (cell != drag.target || previous_group.is_some())
            && let Ok(candidate) = self.desktop.widgets().placement(drag.slot, cell)
        {
            drag.candidate = candidate;
            drag.target = cell;
        }
        self.widget_edit.drag = Some(drag);
        if moved || previous != drag.candidate || previous_group != drag.group {
            self.mark_dirty();
        }
    }
    pub(super) fn widgets_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
    ) -> Option<Option<Effect>> {
        if phase == Phase::Down {
            self.widget_edit.origin = match self.widget_hit(x, y, now) {
                Some(Action::EditWidget(slot) | Action::ResizeWidget(slot)) => {
                    self.widget_rect(slot, now).map(|r| (slot, r))
                }
                _ => None,
            };
        }
        if self.stack_pointer(x, y, phase, now) {
            return Some(None);
        }
        if self.widget_edit.drag.is_some() {
            if !self.widget_edit_visible() || !self.widget_drag_current() {
                self.cancel_widget_edit();
                self.mark_dirty();
                return Some(None);
            }
            if phase == Phase::Cancel {
                self.return_widget_gesture(now);
                return Some(None);
            }
            self.update_widget_drag(x, y, now);
            if phase == Phase::Up {
                if self
                    .launcher_layout(now)
                    .widgets_viewport()
                    .inset(-24)
                    .contains(x, y)
                {
                    let mut from = core::array::from_fn(|slot| {
                        self.widget_rect(slot, now)
                            .unwrap_or(crate::Rect::new(0, 0, 0, 0))
                    });
                    let drag = self.widget_edit.drag.take().expect("active widget drag");
                    self.drag = None;
                    self.press = None;
                    let candidate = drag
                        .group
                        .and_then(|target| self.desktop.widgets().grouped(drag.slot, target).ok())
                        .unwrap_or(drag.candidate);
                    if self.desktop.apply_widget_plan(candidate).is_ok() {
                        self.widget_scroll.stop(self.widget_scroll_max());
                        if let Some(leader) = candidate.leader(drag.slot) {
                            self.widget_edit.selected[leader] = drag.slot as u8;
                        }
                        if !self.reduced_motion {
                            let mut positions = [crate::Rect::new(0, 0, 0, 0); CAPACITY];
                            for (slot, w) in candidate.items.iter().enumerate() {
                                if let Some(w) = w {
                                    let r = self
                                        .launcher_layout(now)
                                        .widget_sized(w.cell, w.span, w.height, 0);
                                    positions[slot] = r;
                                }
                            }
                            let scroll = self.widget_scroll_offset();
                            for r in &mut from {
                                r.y += scroll;
                            }
                            self.widget_edit.reflow = Some(Reflow {
                                from,
                                to: positions,
                                started: now,
                            });
                            self.widget_edit.plan = Some(candidate);
                            self.widget_edit.projected = true;
                        } else {
                            self.advance_widget_reflow(now);
                        }
                        self.system_changed();
                    } else {
                        self.widget_scroll
                            .set_offset(drag.scroll_origin, self.widget_scroll_max());
                    }
                } else {
                    self.return_widget_gesture(now);
                }
            }
            return Some(None);
        }
        if !self.widget_edit_visible() || !self.editing() {
            return None;
        }
        if matches!(phase, Phase::Move | Phase::Up)
            && let Some(mut press) = self.press
            && let Some(Action::EditWidget(slot) | Action::ResizeWidget(slot)) = press.action
            && !press.moved
            && press.axis == Axis::Pending
            && ((x - press.x).unsigned_abs() > 6 || (y - press.y).unsigned_abs() > 6)
            && let Some(rect) = self.widget_rect(slot, now)
        {
            press.last_x = x;
            press.last_y = y;
            self.start_widget_drag(slot, rect, press, now);
            return self.widgets_pointer(x, y, phase, now);
        }
        None
    }
    pub(super) fn widget_reflow_animating(&self, now: u64) -> bool {
        if self.widget_edit_visible()
            && self.widget_edit.drag.is_some_and(|d| {
                d.hover.is_some() && d.group.is_none() && now < d.hover_since.saturating_add(360)
            })
        {
            return true;
        }
        if !self.reduced_motion
            && self.widget_edit_visible()
            && self
                .widget_edit
                .motion
                .is_some_and(|m| now < m.started + 220)
        {
            return true;
        }
        self.widget_edit_visible()
            && !self.reduced_motion
            && self
                .widget_edit
                .reflow
                .is_some_and(|m| now < m.started.saturating_add(180))
    }
    pub(super) fn widget_reflow_final_frame(&self, now: u64, previous: u64) -> bool {
        if self.widget_edit_visible()
            && self.widget_edit.drag.is_some_and(|d| {
                d.hover.is_some()
                    && d.group.is_none()
                    && previous < d.hover_since.saturating_add(360)
                    && now >= d.hover_since.saturating_add(360)
            })
        {
            return true;
        }
        if self.widget_edit_visible()
            && self
                .widget_edit
                .motion
                .is_some_and(|m| previous < m.started + 220 && now >= m.started + 220)
        {
            return true;
        }
        self.widget_edit_visible()
            && self.widget_edit.reflow.is_some_and(|m| {
                previous < m.started.saturating_add(180) && now >= m.started.saturating_add(180)
            })
    }
    fn advance_widget_reflow(&mut self, now: u64) {
        if self.reduced_motion {
            self.widget_edit.reflow = None;
        }
        let plan = self.widget_plan();
        let editing = self.editing() && self.widget_edit_visible();
        if self.widget_edit.plan == Some(plan) && self.widget_edit.projected == editing {
            return;
        }
        let l = self.launcher_layout(now);
        let positions = |plan: &Plan| {
            let cells = layout::widgets::cells(plan);
            let mut result = [crate::Rect::new(0, 0, 0, 0); CAPACITY];
            for (slot, w) in plan.items.iter().enumerate() {
                if let Some(w) = w {
                    let r = l.widget_sized(cells[slot], w.span, w.height, 0);
                    result[slot] = r;
                }
            }
            result
        };
        let to = positions(&plan);
        let from = self.widget_edit.plan.map(|old| {
            let mut from = positions(&old);
            if let Some(motion) = self.widget_edit.reflow {
                for (slot, p) in from.iter_mut().enumerate() {
                    *p = motion.rect(slot, now);
                }
            }
            for slot in 0..CAPACITY {
                if old.items[slot].is_none() {
                    from[slot] = to[slot];
                }
            }
            from
        });
        self.widget_edit.reflow = from
            .filter(|from| *from != to && editing && !self.reduced_motion)
            .map(|from| Reflow {
                from,
                to,
                started: now,
            });
        self.widget_edit.plan = Some(plan);
        self.widget_edit.projected = editing;
    }
    pub fn widget_scroll_offset(&self) -> i32 {
        self.widget_scroll.offset()
    }
    pub fn widget_scroll_max(&self) -> i32 {
        if self.search_replaces_content()
            && self.search_context() == gen_desktop::search::SearchContext::Widgets
        {
            return self.search_scroll_max();
        }
        let max = layout::widgets::scroll_max(
            &self.widget_plan(),
            self.launcher_layout(self.last_frame).widgets_viewport(),
        );
        if self.widget_edit.drag.is_some() {
            let l = self.launcher_layout(self.last_frame);
            let limit = (gen_desktop::widgets::CELLS as i32 / 4 * l.widget_step()
                - 12
                - l.widgets_viewport().h)
                .max(0);
            (max + 2 * l.widget_step()).min(limit)
        } else {
            max
        }
    }
    pub(super) fn widget_dragging(&self) -> bool {
        self.drag
            .is_some_and(|d| matches!(d.item, DragItem::Widget(_)))
    }
    pub(super) fn widget_scroll_origin(&self, y: i32) -> bool {
        let viewport = self.launcher_layout(self.last_frame).widgets_viewport();
        self.widget_surface()
            && self.widget_scroll_max() > 0
            && (viewport.y..viewport.y + viewport.h).contains(&y)
    }
    pub(super) fn reveal_widget_scrollbar(&mut self, now: u64) {
        self.widget_scrollbar_until = now.saturating_add(900);
    }
    pub(crate) fn widget_scrollbar_alpha(&self, now: u64) -> u8 {
        if self.widget_scroll_max() == 0 {
            return 0;
        }
        if self.widget_dragging() || self.press.is_some_and(|p| p.axis == Axis::Vertical) {
            return 180;
        }
        let remaining = self.widget_scrollbar_until.saturating_sub(now);
        if self.reduced_motion && remaining > 0 {
            180
        } else {
            (remaining.min(200) * 180 / 200) as u8
        }
    }
    pub(super) fn widget_scrollbar_fading(&self, now: u64) -> bool {
        let remaining = self.widget_scrollbar_until.saturating_sub(now);
        !self.reduced_motion
            && !self.widget_dragging()
            && !self.press.is_some_and(|p| p.axis == Axis::Vertical)
            && remaining > 0
            && remaining <= 200
    }
    pub(super) fn widget_edge_velocity(&self) -> i32 {
        let Some(drag) = self.drag.filter(|d| matches!(d.item, DragItem::Widget(_))) else {
            return 0;
        };
        let viewport = self.launcher_layout(self.last_frame).widgets_viewport();
        let distance = if drag.y < viewport.y + 44 {
            -(viewport.y + 44 - drag.y).min(44)
        } else if drag.y > viewport.y + viewport.h - 44 {
            (drag.y - (viewport.y + viewport.h - 44)).min(44)
        } else {
            0
        };
        let offset = self.widget_scroll_offset();
        if distance == 0
            || (distance < 0 && offset == 0)
            || (distance > 0 && offset >= self.widget_scroll_max())
        {
            return 0;
        }
        distance.signum() * (80 + distance.abs() * 280 / 44)
    }
    pub(super) fn advance_widgets(&mut self, now: u64) {
        if !self.widget_surface_uncovered() {
            if self.widget_edit.drag.is_some() {
                self.cancel_widget_edit();
            }
            return;
        }
        if self.widget_edit.drag.is_some() && !self.widget_drag_current() {
            self.cancel_widget_edit();
        }
        let max = self.widget_scroll_max();
        self.widget_scroll.advance(now, max);
        let velocity = self.widget_edge_velocity();
        if velocity != 0 {
            // A delayed frame never causes a large jump under a stationary drag.
            let elapsed = now.saturating_sub(self.widget_drag_tick).min(32) as i32;
            self.widget_scroll
                .set_offset(self.widget_scroll_offset() + velocity * elapsed / 1000, max);
            self.reveal_widget_scrollbar(now);
        }
        self.widget_drag_tick = now;
        if let Some(drag) = self.drag.filter(|d| matches!(d.item, DragItem::Widget(_))) {
            self.update_widget_drag(drag.x, drag.y, now);
        }
        self.advance_widget_reflow(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tick(ui: &mut UiState, now: u64) {
        ui.advance(now);
        ui.presented(now);
    }
    fn editing() -> (UiState, Shell) {
        let mut ui = UiState::new();
        ui.navigate(Screen::Widgets, 0);
        tick(&mut ui, 300);
        ui.begin_edit(400);
        tick(&mut ui, 400);
        tick(&mut ui, 600);
        (ui, Shell::new())
    }
    fn center(r: crate::Rect) -> (i32, i32) {
        (r.x + r.w / 2, r.y + r.h / 2)
    }
    #[test]
    fn central_drop_groups_widgets_and_cancel_keeps_the_original_plan() {
        for cancel in [true, false] {
            let (mut ui, shell) = editing();
            let before = ui.desktop.widgets().plan();
            let (x, y) = center(ui.widget_rect(0, 700).unwrap());
            let target =
                ui.launcher_layout(700)
                    .widget_sized(before.items[1].unwrap().cell, 2, 2, 0);
            let (tx, ty) = center(target);
            ui.pointer(x, y, Phase::Down, &shell, 700);
            ui.pointer(tx, ty, Phase::Move, &shell, 730);
            assert_eq!(
                ui.widget_group_target(),
                None,
                "an ordinary crossing pushes its neighbor"
            );
            tick(&mut ui, 1090);
            assert_eq!(
                ui.widget_group_target(),
                Some(1),
                "holding deliberately arms stacking"
            );
            let r = ui.widget_rect(0, 730).unwrap();
            assert_eq!(
                center(r),
                (tx, ty),
                "the card stays attached to the captured point"
            );
            ui.pointer(
                tx,
                ty,
                if cancel { Phase::Cancel } else { Phase::Up },
                &shell,
                1110,
            );
            if cancel {
                assert_eq!(ui.desktop.widgets().plan(), before);
            } else {
                assert_eq!(ui.desktop.widgets().plan().members(0).count(), 2);
                let dropped = ui.widget_rect(0, 1110).unwrap();
                // No return to the old cell after releasing the captured card.
                assert_eq!(center(dropped), (tx, ty));
                assert_eq!(
                    ui.desktop.widgets().items()[0].unwrap().field,
                    before.items[0].unwrap().field
                );
            }
        }
    }
    #[test]
    fn stacked_swipes_track_settle_reverse_and_release_the_frame_deadline() {
        let mut ui = UiState::new();
        let shell = Shell::new();
        ui.navigate(Screen::Widgets, 0);
        ui.desktop
            .apply_widget_plan(ui.desktop.widgets().grouped(0, 1).unwrap())
            .unwrap();
        tick(&mut ui, 500);
        let (x, y) = center(ui.widget_rect(0, 500).unwrap());
        ui.pointer(x, y, Phase::Down, &shell, 600);
        ui.pointer(x - 70, y + 2, Phase::Move, &shell, 650);
        assert_eq!(ui.widget_stack_pose(0, 650).unwrap().0, -70);
        let tracked = ui.widget_stack_pose(1, 650).unwrap();
        ui.pointer(x - 70, y + 2, Phase::Up, &shell, 680);
        assert_eq!(
            ui.widget_stack_pose(1, 680),
            Some(tracked),
            "no release jump"
        );
        assert_eq!(ui.screen, Screen::Widgets);
        assert!(ui.widget_stack_front(1));
        assert!(ui.widget_reflow_animating(700));
        tick(&mut ui, 950);
        assert!(!ui.widget_reflow_animating(950));
        assert_eq!(ui.widget_stack_pose(0, 950), None);
        // A cancelled swipe must expose the same member and smoothly settle.
        ui.pointer(x, y, Phase::Down, &shell, 1000);
        ui.pointer(x + 50, y, Phase::Move, &shell, 1050);
        ui.pointer(x + 50, y, Phase::Cancel, &shell, 1060);
        assert_eq!(ui.widget_stack_pose(1, 1060).unwrap().0, 50);
        tick(&mut ui, 1300);
        assert!(ui.widget_stack_front(1));
        assert_eq!(ui.widget_stack_pose(1, 1300), Some((0, 255)));
        assert_eq!(ui.modal, None);
        ui.clear_private_view(1400);
        assert!(ui.widget_edit.swipe.is_none() && ui.widget_edit.motion.is_none());
    }
    #[test]
    fn four_square_widgets_have_distinct_touch_targets_in_both_hands() {
        for handedness in [
            gen_desktop::Handedness::Right,
            gen_desktop::Handedness::Left,
        ] {
            let mut ui = UiState::new();
            let mut plan = Plan {
                version: gen_desktop::widgets::VERSION,
                items: [None; CAPACITY],
            };
            for i in 0..4 {
                plan.items[i] = Some(gen_desktop::widgets::Widget::new(
                    gen_desktop::data::Field::Uptime,
                    i as u8,
                ));
            }
            ui.apply_widget_plan(plan).unwrap();
            ui.desktop.set_handedness(handedness);
            ui.navigate(Screen::Widgets, 0);
            tick(&mut ui, 500);
            let first = ui.widget_rect(0, 500).unwrap();
            for i in 0..4 {
                let r = ui.widget_rect(i, 500).unwrap();
                assert_eq!((r.w, r.h, r.y), (first.w, first.w, first.y));
                assert!(r.w >= 44);
                let (x, y) = center(r);
                assert_eq!(ui.widget_hit(x, y, 500), Some(Action::EditWidget(i)));
            }
        }
    }
    #[test]
    fn edit_metadata_is_bounded_and_contains_only_widget_plans_and_geometry() {
        extern crate std;
        let bytes = core::mem::size_of::<WidgetEdit>();
        std::println!(
            "WIDGET_EDIT_METADATA bytes={bytes} plan={} ui={}",
            core::mem::size_of::<Plan>(),
            core::mem::size_of::<UiState>()
        );
        assert!(bytes <= 4096);
    }
    #[test]
    fn background_hold_enters_editing_at_450ms_and_consumes_the_release() {
        let mut ui = UiState::new();
        let shell = Shell::new();
        ui.navigate(Screen::Widgets, 0);
        tick(&mut ui, 300);
        assert!(ui.widget_add_rect(300).is_none());
        ui.pointer(300, 620, Phase::Down, &shell, 400);
        tick(&mut ui, 849);
        assert!(!ui.editing());
        tick(&mut ui, 850);
        assert!(ui.editing());
        ui.pointer(300, 620, Phase::Up, &shell, 860);
        assert!(ui.modal().is_none());
        let (x, y) = center(ui.widget_add_rect(1100).unwrap());
        assert_eq!(
            ui.widget_hit(x, y, 1100),
            Some(Action::Open(Modal::WidgetEditor(None)))
        );
        ui.pointer(x, y, Phase::Down, &shell, 1100);
        ui.pointer(x, y, Phase::Up, &shell, 1120);
        assert_eq!(ui.modal(), Some(Modal::WidgetEditor(None)));
    }
    #[test]
    fn drag_is_pure_retargets_without_a_jump_and_commits_its_exact_candidate() {
        let (mut ui, shell) = editing();
        let before = ui.desktop.widgets().plan();
        let (x, y) = center(ui.widget_rect(0, 700).unwrap());
        ui.pointer(x, y, Phase::Down, &shell, 700);
        let l = ui.launcher_layout(720);
        let target = l.widget(3, 1, 0);
        let (tx, ty) = center(target);
        ui.pointer(tx, ty, Phase::Move, &shell, 720);
        tick(&mut ui, 720);
        assert_eq!(ui.desktop.widgets().plan(), before);
        assert_eq!(
            ui.widget_edit.drag.unwrap().candidate,
            ui.desktop.widgets().placement(0, 2).unwrap()
        );
        let neighbor = ui.widget_rect(1, 770).unwrap();
        let left = l.widget(2, 1, 0);
        let (lx, ly) = center(left);
        ui.pointer(lx, ly, Phase::Move, &shell, 770);
        tick(&mut ui, 770);
        assert_eq!(
            ui.widget_rect(1, 770),
            Some(neighbor),
            "retarget begins at the visible position"
        );
        let candidate = ui.widget_edit.drag.unwrap().candidate;
        ui.pointer(left.x + left.w + 7, ly, Phase::Move, &shell, 780);
        assert_eq!(
            ui.widget_edit.drag.unwrap().candidate,
            candidate,
            "12px target hysteresis"
        );
        ui.pointer(lx, ly, Phase::Up, &shell, 800);
        assert_eq!(ui.desktop.widgets().plan(), candidate);
        assert!(ui.widget_edit.drag.is_none());
        assert!(ui.editing());
        assert!(ui.modal().is_none());
    }
    #[test]
    fn cancellation_revision_changes_and_lock_never_undo_a_previous_drop() {
        let (mut ui, shell) = editing();
        let committed = ui.desktop.widgets().placement(0, 2).unwrap();
        ui.desktop.apply_widget_plan(committed).unwrap();
        tick(&mut ui, 700);
        for outcome in 0..4 {
            let at = 1000 + outcome * 500;
            let (x, y) = center(ui.widget_rect(1, at).unwrap());
            ui.pointer(x, y, Phase::Down, &shell, at);
            let (tx, ty) = center(ui.launcher_layout(at).widget(3, 1, 0));
            ui.pointer(tx, ty, Phase::Move, &shell, at + 20);
            assert!(ui.widget_edit.drag.is_some());
            match outcome {
                0 => {
                    ui.pointer(tx, ty, Phase::Cancel, &shell, at + 30);
                }
                1 => {
                    ui.pointer(470, ty, Phase::Up, &shell, at + 30);
                }
                2 => {
                    ui.desktop.set_brightness(70);
                    ui.pointer(tx, ty, Phase::Up, &shell, at + 30);
                }
                _ => {
                    ui.lock_prompt(at + 30);
                    tick(&mut ui, at + 30);
                }
            }
            assert!(ui.widget_edit.drag.is_none());
            assert_eq!(ui.desktop.widgets().plan(), committed);
        }
    }
    #[test]
    fn remove_only_changes_the_board_and_edit_feedback_respects_reduced_motion() {
        let (mut ui, shell) = editing();
        let audit = shell.policy().audit().len();
        let before = ui.desktop.widgets().plan();
        let rect = ui.widget_rect(1, 700).unwrap();
        let (x, y) = center(layout::widgets::remove(rect, ui.desktop.handedness()));
        assert_eq!(ui.widget_hit(x, y, 700), Some(Action::RemoveWidgetAt(1)));
        ui.pointer(x, y, Phase::Down, &shell, 700);
        ui.pointer(x, y, Phase::Up, &shell, 720);
        assert!(ui.desktop.widgets().items()[1].is_none());
        assert_eq!(
            ui.desktop.widgets().items()[0].unwrap().field,
            before.items[0].unwrap().field
        );
        assert_eq!(shell.policy().audit().len(), audit);
        ui.activate(Action::GraphicsMode(gen_system::graphics::Mode::Low), 800);
        tick(&mut ui, 800);
        let first = ui.widget_rect(0, 800);
        assert_eq!(first, ui.widget_rect(0, 1000));
        assert!(!ui.widget_reflow_animating(800));
        ui.end_edit();
        assert!(ui.widget_add_rect(1000).is_none());
        assert!(ui.desktop.widgets().items()[1].is_none());
    }
    #[test]
    fn edit_cards_mirror_and_toolbar_keeps_add_before_done_with_the_same_hit_actions() {
        let mut right = None;
        for hand in gen_desktop::Handedness::ALL {
            let (mut ui, shell) = editing();
            ui.activate(Action::Handedness(hand), 650);
            ui.activate(Action::GraphicsMode(gen_system::graphics::Mode::Low), 660);
            ui.begin_edit(700);
            tick(&mut ui, 900);
            let card = ui.widget_rect(0, 900).unwrap();
            let remove = layout::widgets::remove(card, hand);
            let done = ui.widget_done_rect(900).unwrap();
            let add = ui.widget_add_rect(900).unwrap();
            if let Some(previous) = right {
                for (a, b) in [card, remove].into_iter().zip(previous) {
                    let b: crate::Rect = b;
                    assert_eq!(a.x, crate::WIDTH as i32 - b.x - b.w);
                    assert_eq!((a.y, a.w, a.h), (b.y, b.w, b.h));
                }
            } else {
                right = Some([card, remove]);
            }
            assert_eq!(add.x + add.w + 8, done.x);
            assert_eq!(add.y, done.y);
            let (x, y) = center(remove);
            assert_eq!(ui.widget_hit(x, y, 900), Some(Action::RemoveWidgetAt(0)));
            ui.pointer(x, y, Phase::Down, &shell, 900);
            ui.pointer(x, y, Phase::Up, &shell, 916);
            assert!(ui.desktop.widgets().items()[0].is_none());
            let (x, y) = center(done);
            assert_eq!(
                ui.widget_hit(x, y, 930),
                Some(Action::Orbit(orbit::OrbitAction::Done))
            );
            ui.pointer(x, y, Phase::Down, &shell, 930);
            ui.pointer(x, y, Phase::Up, &shell, 946);
            assert!(!ui.editing());
        }
    }
}
