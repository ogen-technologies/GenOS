//! Shared public-call geometry for rendering, keyboard and touch.
use crate::{Action, HEIGHT, Rect, UiState, WIDTH};
use gen_app_contract::telephony::{CallAction, CallState};
#[derive(Clone, Copy)]
pub struct Layout {
    pub surface: Rect,
    pub back: Rect,
    pub title: Rect,
    pub progress: i32,
    rows: usize,
}
impl Layout {
    pub fn new(ui: &UiState, now: u64) -> Self {
        let progress = ui.public_calls_progress(now);
        let banner = Rect::new(24, 72, WIDTH as i32 - 48, 64);
        let full = Rect::new(16, 72, WIDTH as i32 - 32, HEIGHT as i32 - 96);
        let surface = if ui.navigation_spec().animation == crate::navigation::Animation::Fade {
            full
        } else {
            crate::launcher_space::morph(banner, full, progress)
        };
        let header = Rect::new(full.x + 12, full.y + 12, full.w - 24, 48);
        Self {
            surface,
            back: super::navigation::back(header, ui.handedness()),
            title: super::navigation::title(header, ui.handedness()),
            progress,
            rows: ui.public_call_count(),
        }
    }
    pub fn row(self, index: usize) -> Rect {
        let top = 156;
        let available = HEIGHT as i32 - top - 40;
        let pitch = (available / self.rows.max(1) as i32).min(200);
        Rect::new(
            28,
            top + index as i32 * pitch,
            WIDTH as i32 - 56,
            pitch - 12,
        )
    }
    pub fn action(self, index: usize, secondary: bool, ui: &UiState) -> Rect {
        let row = self.row(index);
        let x = if secondary {
            row.x + row.w - 176
        } else {
            row.x + 12
        };
        Rect::new(
            ui.handedness().x(x, 164, WIDTH as i32),
            row.y + row.h - 52,
            164,
            44,
        )
    }
}
pub fn primary(ui: &UiState, index: usize) -> Option<CallAction> {
    let value = ui.public_call(index)?;
    match value.call.state {
        CallState::Incoming => Some(CallAction::Answer),
        CallState::Active if value.hold_supported && !ui.session_covered() => {
            Some(CallAction::Hold)
        }
        CallState::Held if value.hold_supported && !ui.session_covered() => {
            Some(CallAction::Resume)
        }
        _ => None,
    }
}
pub fn hit(ui: &UiState, x: i32, y: i32, now: u64) -> Option<Action> {
    if !ui.public_calls_visible() {
        return None;
    }
    let layout = Layout::new(ui, now);
    if !ui.public_calls_expanded() {
        return layout.surface.contains(x, y).then_some(Action::CallExpand);
    }
    if layout.progress < 900 {
        return None;
    }
    if super::circle_hit(layout.back, x, y) {
        return Some(Action::CallMinimize);
    }
    for index in 0..ui.public_call_count() {
        let value = ui.public_call(index)?;
        if let Some(action) = primary(ui, index)
            && layout.action(index, false, ui).contains(x, y)
            && ui.call_action_enabled(value.call.id, action)
        {
            return Some(Action::CallControl(value.call.id, action));
        }
        if layout.action(index, true, ui).contains(x, y)
            && ui.call_action_enabled(value.call.id, CallAction::Hangup)
        {
            return Some(Action::CallControl(value.call.id, CallAction::Hangup));
        }
    }
    None
}
