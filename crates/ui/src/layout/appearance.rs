//! A single geometry for the optical preview, slider and touch capture.
use crate::{Rect, state::Action};

pub const PANEL: Rect = Rect::new(16, 84, 448, crate::HEIGHT as i32 - 106);
pub const CLOSE: Rect = Rect::new(404, 100, 44, 44);
pub const CAPTION_Y: i32 = 114;
pub const TITLE_Y: i32 = 138;
pub const QUALITY_Y: i32 = 178;
pub const MOTION: Rect = Rect::new(36, 288, 408, 52);
pub const CONTRAST: Rect = Rect::new(36, 350, 408, 52);
pub const NAVIGATION_Y: i32 = 420;
pub const OPTICS_Y: i32 = 538;
pub const OPTICS_STATUS_Y: i32 = 570;
pub const HANDEDNESS_Y: i32 = 696;
pub const PREVIEW: Rect = Rect::new(366, 532, 64, 64);
pub const TRACK: Rect = Rect::new(52, 606, 376, 4);
pub const SLIDER: Rect = Rect::new(36, 584, 408, 44);
pub fn graphics_choice(index: usize) -> Rect {
    Rect::new(80 + index as i32 * 136, 202, 48, 48)
}
pub fn navigation_choice(index: usize) -> Rect {
    Rect::new(80 + index as i32 * 136, 448, 48, 48)
}
pub fn handedness_choice(index: usize) -> Rect {
    Rect::new(36 + index as i32 * 208, 720, 200, 48)
}
pub fn handedness_hit(x: i32, y: i32) -> Option<Action> {
    gen_desktop::Handedness::ALL
        .into_iter()
        .enumerate()
        .find_map(|(i, handedness)| {
            handedness_choice(i)
                .contains(x, y)
                .then_some(Action::Handedness(handedness))
        })
}
pub fn graphics_hit(x: i32, y: i32) -> Option<Action> {
    gen_system::graphics::Mode::ALL
        .into_iter()
        .enumerate()
        .find_map(|(i, mode)| {
            super::circle_hit(graphics_choice(i), x, y).then_some(Action::GraphicsMode(mode))
        })
}

pub fn slider() -> super::slider::SliderLayout {
    super::slider::SliderLayout::new(TRACK, 0, 100)
}
pub fn strength(x: i32) -> u8 {
    slider().value(x)
}
pub fn thumb(strength: u8) -> Rect {
    slider().thumb(strength)
}
pub fn preset(index: usize) -> Rect {
    Rect::new(86 + index as i32 * 136, 636, 36, 36)
}
pub(super) fn hit(x: i32, y: i32, current: u8) -> Option<Action> {
    if SLIDER.contains(x, y) {
        return Some(Action::RefractionSlider(
            slider().pressed_value(x, y, current),
        ));
    }
    gen_desktop::appearance::REFRACTION_PRESETS
        .iter()
        .enumerate()
        .find_map(|(i, (strength, _))| {
            super::circle_hit(preset(i), x, y).then_some(Action::Refraction(*strength))
        })
}
