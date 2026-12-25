//! Shared folder editor geometry; its list scrolls independently of the launcher.
use super::*;
pub const ADD: Rect = Rect::new(218, CENTER.y + CENTER.h + 154, 44, 44);
pub const CLOSE: Rect = Rect::new(384, 146, 44, 44);
pub const NAME: Rect = Rect::new(56, 236, 300, 60);
pub const SAVE: Rect = Rect::new(368, 244, 44, 44);
fn mirrored(ui: &UiState, mut rect: Rect) -> Rect {
    rect.x = ui.handedness().x(rect.x, rect.w, crate::WIDTH as i32);
    rect
}
pub fn close(ui: &UiState) -> Rect {
    if matches!(
        ui.orbit_editor_mode(),
        Some(crate::state::orbit::EditorMode::Move {
            target: Some(_),
            ..
        })
    ) {
        super::navigation::companion(Rect::new(48, 146, 380, 44), ui.handedness())
    } else {
        mirrored(ui, CLOSE)
    }
}
pub fn back(ui: &UiState) -> Rect {
    super::navigation::back(Rect::new(48, 146, 380, 44), ui.handedness())
}
pub fn name(ui: &UiState) -> Rect {
    mirrored(ui, NAME)
}
pub fn save(ui: &UiState) -> Rect {
    mirrored(ui, SAVE)
}
pub const LIST: ListLayout = ListLayout {
    viewport: Rect::new(44, 218, 392, bottom(720) - 218),
    row_height: 64,
};
pub fn panel(ui: &UiState) -> Rect {
    let height = if ui.orbit_naming() {
        210
    } else {
        (78 + ui.list_count() as i32 * LIST.row_height + 12).clamp(210, bottom(736) - 132)
    };
    Rect::new(32, 132, 416, height)
}
pub fn hit(ui: &UiState, x: i32, y: i32) -> Option<Action> {
    use crate::state::orbit::{EditorMode, OrbitAction};
    if circle_hit(close(ui), x, y) {
        return Some(Action::Close);
    }
    if matches!(
        ui.orbit_editor_mode(),
        Some(EditorMode::Move {
            target: Some(_),
            ..
        })
    ) && circle_hit(back(ui), x, y)
    {
        return Some(Action::Orbit(OrbitAction::Parent));
    }
    if ui.orbit_naming() {
        if name(ui).contains(x, y) {
            return Some(Action::Orbit(OrbitAction::FocusName));
        }
        if circle_hit(save(ui), x, y) {
            return Some(Action::Orbit(OrbitAction::SaveName));
        }
        return None;
    }
    let action = ui.orbit_row_action(ui.list_index(x, y)?)?;
    ui.orbit_row_enabled(action)
        .then_some(Action::Orbit(action))
}
