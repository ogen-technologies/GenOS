//! Bottom-edge exits always return to the task's original launch view.
//! Gesture duration and pauses never introduce a second navigation route.
use super::*;
use workspace::{APP_EXIT_SLOP, Finish, Gesture};
impl UiState {
    pub(super) fn system_pointer(
        &mut self,
        x: i32,
        y: i32,
        phase: Phase,
        now: u64,
    ) -> Option<Option<Effect>> {
        self.advance_workspace(now);
        if !self.navigation_available() || self.modal == Some(Modal::Communication) {
            return None;
        }
        self.foreground_window()?;
        if self.modal == Some(Modal::Controls) && self.workspace.gesture.is_none() {
            return None;
        }
        let mut window_origin = None;
        if phase == Phase::Down
            && layout::tasks::EDGE.contains(x, y)
            && self
                .workspace
                .motion
                .is_some_and(|motion| motion.finish == Finish::Stay)
        {
            window_origin = Some(self.window_rect(now));
            self.workspace.motion = None;
        }
        if self.workspace.motion.is_some() {
            return Some(None);
        }
        if phase == Phase::Down {
            if !layout::tasks::EDGE.contains(x, y) {
                return None;
            }
            let gesture = Gesture {
                pending: window_origin.is_none() && !layout::tasks::EDGE_EXCLUSIVE.contains(x, y),
                x,
                y,
                last_x: x,
                last_y: y,
                axis: Axis::Pending,
                window_origin,
            };
            self.workspace.gesture = Some(gesture);
            if gesture.pending {
                return None;
            }
            self.capture_system_gesture(gesture);
            return Some(None);
        }
        let mut gesture = self.workspace.gesture?;
        let (x, y) = if phase == Phase::Cancel {
            (gesture.last_x, gesture.last_y)
        } else {
            (x, y)
        };
        let dx = x - gesture.x;
        let dy = y - gesture.y;
        if gesture.pending {
            if phase != Phase::Cancel && -dy > APP_EXIT_SLOP && -dy > dx.abs() {
                gesture.pending = false;
                self.capture_system_gesture(gesture);
            } else {
                if matches!(phase, Phase::Up | Phase::Cancel)
                    || dy > APP_EXIT_SLOP
                    || dx.abs() > APP_EXIT_SLOP && dx.abs() >= dy.abs()
                {
                    self.workspace.gesture = None;
                }
                return None;
            }
        }
        if gesture.axis == Axis::Pending && (dx.abs() > APP_EXIT_SLOP || dy.abs() > APP_EXIT_SLOP) {
            gesture.axis = if dx.abs() > dy.abs() {
                Axis::Horizontal
            } else {
                Axis::Vertical
            };
            self.save_window();
            self.keyboard.blur();
            self.clear_application_input();
        }
        gesture.last_x = x;
        gesture.last_y = y;
        self.workspace.gesture = Some(gesture);
        self.mark_dirty();
        match phase {
            Phase::Move => Some(None),
            Phase::Cancel => {
                self.cancel_window_exit(gesture, dy, now);
                Some(None)
            }
            Phase::Up => {
                if gesture.axis == Axis::Horizontal && dx.abs() > 72 && self.workspace.count() > 1 {
                    self.workspace.gesture = None;
                    let index = if dx < 0 { 1 } else { 0 };
                    return Some(self.resume_task(self.open_task_app(index)?, None, now));
                }
                if gesture.axis == Axis::Vertical && -dy >= workspace::APP_EXIT_MIN_LIFT {
                    self.window_home(now, false);
                } else {
                    self.cancel_window_exit(gesture, dy, now);
                }
                self.workspace.gesture = None;
                Some(None)
            }
            Phase::Down => Some(None),
        }
    }
    fn cancel_window_exit(&mut self, gesture: Gesture, dy: i32, now: u64) {
        let (from, radius) = self.window_rect(now);
        self.workspace.gesture = None;
        if dy < -8 || gesture.window_origin.is_some() {
            self.workspace.motion = Some(workspace::Motion {
                from,
                to: layout::tasks::WINDOW,
                from_radius: radius,
                to_radius: 0,
                start: now,
                finish: Finish::Stay,
                background: self.launcher_return().destination.screen,
            });
        }
    }
    fn capture_system_gesture(&mut self, gesture: Gesture) {
        self.route_motion = None;
        self.prepare_window_background();
        self.workspace.gesture = Some(gesture);
        self.press = None;
        self.drag = None;
        self.keyboard.cancel();
        self.mark_dirty();
    }
}
