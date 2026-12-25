//! Bounded public placement previews, neighbor reflow and one pool scroll.
//! Covered content keeps its own offset; only an admitted drop edits Desktop.
use super::*;
use crate::controls_layout::{ControlsLayout, HeaderLayout};
use crate::navigation::{Animation, Direction, Motion, Spec};
use gen_desktop::controls::{Arrangement, Destination};

// Logical control coordinates are bounded by the supported viewport and 64
// rows, far below i16. Compact public poses keep a growing control catalogue
// within the existing interaction budget; drawing still uses exact i32 math.
type Positions = [(i16, i16); Control::ALL.len()];
fn position(x: i32, y: i32) -> (i16, i16) {
    (
        i16::try_from(x).expect("bounded controls x"),
        i16::try_from(y).expect("bounded controls y"),
    )
}
#[derive(Clone, Copy)]
struct ControlDrag {
    base: Arrangement,
    candidate: Arrangement,
    revision: u64,
    scroll_origin: i32,
    tick: u64,
}

pub(crate) struct Controls {
    scroll: scroll::Scroll,
    source: Option<HeaderLayout>,
    pointer: bool,
    drag: Option<ControlDrag>,
    reflow: Option<Motion<Positions>>,
}
impl Controls {
    pub const fn new() -> Self {
        Self {
            scroll: scroll::Scroll::new(),
            source: None,
            pointer: false,
            drag: None,
            reflow: None,
        }
    }
    pub fn begin(&mut self, header: HeaderLayout) {
        *self = Self::new();
        self.source = Some(header);
    }
}
impl UiState {
    /// The preview is public placement metadata; the persistent Desktop is
    /// changed only by a valid release, never by a movement or rendering pass.
    pub fn controls_arrangement(&self) -> &Arrangement {
        self.controls
            .drag
            .as_ref()
            .map_or(self.desktop.controls(), |d| &d.candidate)
    }
    pub fn control_rect(&self, control: Control, now: u64) -> crate::Rect {
        let l = self.controls_layout(now);
        self.control_rect_in(l, control, now)
    }
    pub(crate) fn control_rect_in(
        &self,
        l: ControlsLayout,
        control: Control,
        now: u64,
    ) -> crate::Rect {
        let arrangement = self.controls_arrangement();
        let mut r = l.control(arrangement, control);
        if !arrangement.is_pinned(control)
            && self.controls_expanded(now)
            && let Some(m) = self.controls.reflow
        {
            let index = Control::ALL.iter().position(|c| *c == control).unwrap();
            let p = m.progress(now);
            r.x =
                crate::launcher_space::mix(i32::from(m.from[index].0), i32::from(m.to[index].0), p);
            r.y =
                crate::launcher_space::mix(i32::from(m.from[index].1), i32::from(m.to[index].1), p)
                    - l.pool_scroll();
        }
        r
    }
    pub(crate) fn hit_control(&self, control: Control, x: i32, y: i32, now: u64) -> bool {
        let l = self.controls_layout(now);
        l.hit_rect(
            self.control_rect_in(l, control, now),
            self.controls_arrangement().is_pinned(control),
            x,
            y,
        )
    }
    pub fn controls_drop_target(&self, x: i32, y: i32, now: u64) -> Option<Destination> {
        self.controls.drag?;
        self.controls_layout(now).drop_target(x, y)
    }
    pub(super) fn controls_close_origin(&self, x: i32, y: i32, now: u64) -> bool {
        let l = self.controls_layout(now);
        !Control::ALL.into_iter().any(|control| {
            l.hit_rect(
                self.control_rect_in(l, control, now),
                self.controls_arrangement().is_pinned(control),
                x,
                y,
            )
        }) && !l.brightness.contains(x, y)
            && !l.privacy.contains(x, y)
            && !l.notifications().contains(x, y)
    }
    fn control_positions(&self, now: u64) -> Positions {
        let l = self.controls_layout(now);
        Control::ALL.map(|control| {
            let r = self.control_rect_in(l, control, now);
            position(r.x, r.y + l.pool_scroll())
        })
    }
    fn reflow_controls(&mut self, from: Positions, now: u64) {
        let l = self.controls_layout(now);
        let to = Control::ALL.map(|control| {
            let r = l.control(self.controls_arrangement(), control);
            position(r.x, r.y + l.pool_scroll())
        });
        self.controls.reflow = (from != to && !self.reduced_motion).then(|| {
            Motion::new(
                from,
                to,
                Direction::Forward,
                Spec::new(Animation::Slide, 180),
                now,
            )
        });
    }
    pub(super) fn begin_control_drag(&mut self, control: Control, now: u64) {
        self.controls.scroll.stop(self.controls_scroll_max());
        self.controls.pointer = false;
        self.controls.drag = Some(ControlDrag {
            base: *self.desktop.controls(),
            candidate: *self.desktop.controls(),
            revision: self.desktop.revision(),
            scroll_origin: self.controls_scroll_offset(),
            tick: now,
        });
        if let Some(p) = self.press.as_mut() {
            p.held = true;
            self.drag = Some(Drag {
                item: DragItem::Control(control),
                x: p.last_x,
                y: p.last_y,
            });
        }
        self.mark_dirty();
    }
    fn update_control_drag(&mut self, x: i32, y: i32, now: u64) {
        let Some(d) = self.controls.drag else {
            return;
        };
        if self.desktop.revision() != d.revision {
            self.cancel_controls_touch();
            self.press = None;
            self.mark_dirty();
            return;
        }
        let Some(Drag {
            item: DragItem::Control(control),
            ..
        }) = self.drag
        else {
            return;
        };
        let mut candidate = d.base;
        if let Some(target @ Destination::Grid(_)) = self.controls_drop_target(x, y, now) {
            candidate.place(control, target);
        }
        if candidate != d.candidate {
            let from = self.control_positions(now);
            self.controls.drag.as_mut().unwrap().candidate = candidate;
            self.reflow_controls(from, now);
        }
    }
    pub(super) fn finish_control_drag(&mut self, x: i32, y: i32, now: u64, cancel: bool) {
        if !cancel {
            self.update_control_drag(x, y, now);
        }
        let Some(d) = self.controls.drag else {
            return;
        };
        let target = (!cancel)
            .then(|| self.controls_drop_target(x, y, now))
            .flatten();
        let mut from = self.control_positions(now);
        if let (
            Some(target),
            Some(Drag {
                item: DragItem::Control(control),
                ..
            }),
        ) = (target, self.drag)
        {
            self.desktop.move_control(control, target);
        } else {
            self.controls
                .scroll
                .set_offset(d.scroll_origin, self.controls_scroll_max());
        }
        if let Some(Drag {
            item: DragItem::Control(control),
            x,
            y,
        }) = self.drag
        {
            let index = Control::ALL.iter().position(|c| *c == control).unwrap();
            from[index] = position(x - 30, y - 30 + self.controls_scroll_offset());
        }
        self.controls.drag = None;
        self.drag = None;
        self.press = None;
        self.reflow_controls(from, now);
        self.mark_dirty();
    }
    fn controls_edge_velocity(&self) -> i32 {
        let Some(Drag {
            item: DragItem::Control(_),
            x,
            y,
        }) = self.drag
        else {
            return 0;
        };
        if self.controls.drag.is_none() {
            return 0;
        }
        let r = self.controls_layout(self.last_frame).grid_viewport;
        if !r.contains(x, y) {
            return 0;
        }
        let offset = self.controls_scroll_offset();
        if y < r.y + 32 && offset > 0 {
            -240
        } else if y >= r.y + r.h - 32 && offset < self.controls_scroll_max() {
            240
        } else {
            0
        }
    }
    pub(super) fn mirror_controls_source(&mut self, handedness: gen_desktop::Handedness) {
        if let Some(header) = self.controls.source.as_mut() {
            *header = HeaderLayout::new(header.width, handedness);
        }
    }
    pub fn header_layout(&self) -> HeaderLayout {
        self.header_layout_at(self.desktop_windows.presentation_at.max(self.last_frame))
    }
    pub fn header_layout_at(&self, now: u64) -> HeaderLayout {
        let mut l = HeaderLayout::new(crate::WIDTH as i32, self.desktop.handedness());
        if layout::desktop::ENABLED {
            l.clock = self.desktop_header_search(now).clock;
        }
        l
    }
    pub fn controls_layout(&self, now: u64) -> ControlsLayout {
        let font = crate::Font::Small;
        let width = Control::ALL
            .into_iter()
            .map(|control| crate::typography::width(self.tr(control.name()), font))
            .max()
            .unwrap_or(0);
        ControlsLayout::for_viewport(
            self.controls
                .source
                .unwrap_or_else(|| self.header_layout_at(now)),
            self.progress(now) as i32,
            crate::HEIGHT as i32,
            font,
            width,
            0,
        )
        .with_pool_scroll(
            self.controls_arrangement().pool_span(),
            self.controls.scroll.offset(),
        )
    }
    pub fn controls_scroll_offset(&self) -> i32 {
        self.controls
            .scroll
            .offset()
            .min(self.controls_scroll_max())
    }
    pub fn controls_scroll_max(&self) -> i32 {
        self.controls_layout(self.last_frame)
            .max_scroll(self.controls_arrangement().pool_span())
    }
    pub(super) fn advance_controls(&mut self, now: u64) {
        if self.modal != Some(Modal::Controls) {
            self.controls.pointer = false;
            if self.controls.drag.is_some() || self.controls.reflow.is_some() {
                self.cancel_controls_touch();
            }
            return;
        }
        let max = self.controls_scroll_max();
        if self.controls_expanded(now) {
            self.controls.scroll.advance(now, max);
            if let Some(d) = self.controls.drag {
                let velocity = self.controls_edge_velocity();
                let elapsed = now.saturating_sub(d.tick).min(32) as i32;
                if velocity != 0 {
                    self.controls.scroll.set_offset(
                        self.controls_scroll_offset() + velocity * elapsed / 1000,
                        max,
                    );
                    self.mark_dirty();
                }
                self.controls.drag.as_mut().unwrap().tick = now;
                if let Some(pointer) = self.drag {
                    self.update_control_drag(pointer.x, pointer.y, now);
                }
            }
            if self.reduced_motion || self.controls.reflow.is_some_and(|m| !m.active(now)) {
                self.controls.reflow = None;
            }
        } else {
            self.cancel_controls_touch();
        }
    }
    pub(super) fn cancel_controls_touch(&mut self) {
        if let Some(d) = self.controls.drag.take() {
            self.controls
                .scroll
                .set_offset(d.scroll_origin, self.controls_scroll_max());
            if self
                .drag
                .is_some_and(|d| matches!(d.item, DragItem::Control(_)))
            {
                self.drag = None;
            }
        }
        self.controls.reflow = None;
        self.controls.pointer = false;
        self.controls.scroll.stop(self.controls_scroll_max());
    }
    pub(super) fn controls_animating(&self, now: u64) -> bool {
        self.modal == Some(Modal::Controls)
            && (self.controls.scroll.animating(now)
                || self.controls_edge_velocity() != 0
                || self.controls.reflow.is_some_and(|m| m.active(now)))
    }
    pub(super) fn controls_final_frame(&self, now: u64, last: u64) -> bool {
        self.modal == Some(Modal::Controls)
            && (self.controls.scroll.final_frame(now, last)
                || self
                    .controls
                    .reflow
                    .is_some_and(|m| m.active(last) && !m.active(now)))
    }
    pub(super) fn controls_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        shell: &Shell,
        now: u64,
    ) -> Option<Option<Effect>> {
        if self.controls.drag.is_some() {
            // Cancel reports may carry arbitrary adapter coordinates. Keep the
            // last admitted point for the return animation, before arithmetic.
            if matches!(phase, Phase::Move | Phase::Up) {
                if let Some(drag) = self.drag.as_mut() {
                    drag.x = x;
                    drag.y = y;
                }
                self.update_control_drag(x, y, now);
            }
            if matches!(phase, Phase::Up | Phase::Cancel | Phase::Down) {
                self.finish_control_drag(x, y, now, phase != Phase::Up);
            }
            self.mark_dirty();
            return Some(None);
        }
        if !self.controls_expanded(now) || self.drag.is_some() {
            self.controls.pointer = false;
            return None;
        }
        let observed = self.motion_time(now);
        let l = self.controls_layout(now);
        if phase == Phase::Down {
            self.controls.pointer = false;
            if !l.grid_viewport.contains(x, y) || self.controls_close_origin(x, y, now) {
                return None;
            }
            self.advance_controls(now);
            let moving = self.controls.scroll.animating(now);
            self.controls.scroll.begin(y, observed);
            self.controls.pointer = true;
            self.press = Some(Press {
                slider_origin: 0,
                action: if moving {
                    None
                } else {
                    layout::hit_at(self, shell, x, y, now)
                },
                x,
                y,
                last_x: x,
                last_y: y,
                sampled: observed,
                observed_start: observed,
                velocity_x: 0,
                motion_x: motion::History::new(x, observed),
                pan_origin: 0,
                resumed: false,
                started: now,
                moved: moving,
                axis: Axis::Pending,
                held: false,
            });
            self.mark_dirty();
            return Some(None);
        }
        if !self.controls.pointer {
            return None;
        }
        let Some(mut press) = self.press else {
            self.controls.pointer = false;
            return Some(None);
        };
        let max = self.controls_scroll_max();
        if phase == Phase::Cancel {
            self.controls
                .scroll
                .release_sampled(observed, now, self.reduced_motion, true, max);
            self.controls.pointer = false;
            self.press = None;
            self.mark_dirty();
            return Some(None);
        }
        let dx = x.saturating_sub(press.x).unsigned_abs();
        let dy = y.saturating_sub(press.y).unsigned_abs();
        if dx > 14 || dy > 14 {
            press.moved = true;
            if press.axis == Axis::Pending && dy > dx {
                press.axis = Axis::Vertical;
            }
        }
        if press.axis == Axis::Vertical && (phase != Phase::Up || y != press.last_y) {
            self.controls.scroll.track(y, observed, max);
        }
        press.last_x = x;
        press.last_y = y;
        self.press = Some(press);
        self.begin_hold(now);
        if self.drag.is_some() {
            self.controls.pointer = false;
            if phase == Phase::Up {
                self.finish_control_drag(x, y, now, false);
            }
            return Some(None);
        }
        self.mark_dirty();
        if phase == Phase::Move {
            return Some(None);
        }
        self.controls.pointer = false;
        self.press = None;
        if press.axis == Axis::Vertical {
            self.controls
                .scroll
                .release_sampled(observed, now, self.reduced_motion, false, max);
        } else if !press.moved && !press.held {
            let released = layout::hit_at(self, shell, x, y, now);
            if released == press.action {
                return Some(released.and_then(|a| self.activate(a, now)));
            }
        }
        Some(None)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    #[test]
    fn controls_metadata_is_bounded_to_scroll_public_placement_and_reflow() {
        let size = core::mem::size_of::<Controls>();
        let scroll = core::mem::size_of::<scroll::Scroll>();
        let header = core::mem::size_of::<Option<HeaderLayout>>();
        assert!(
            // Two placement snapshots gain 52 bytes each for persistent gaps.
            size <= 568 + 2 * (gen_desktop::controls::GRID_CAPACITY - Control::ALL.len()),
            "the Controls interaction metadata budget is explicit: {size} bytes"
        );
        assert!(
            size <= scroll
                + header
                + 8
                + core::mem::size_of::<Option<ControlDrag>>()
                + core::mem::size_of::<Option<Motion<Positions>>>()
        );
        std::println!("Controls metadata={size} bytes, Scroll={scroll}, captured header={header}");
        std::println!(
            "Arrangement={} Desktop={} UiState={}",
            core::mem::size_of::<Arrangement>(),
            core::mem::size_of::<gen_desktop::Desktop>(),
            core::mem::size_of::<UiState>()
        );
    }
}
