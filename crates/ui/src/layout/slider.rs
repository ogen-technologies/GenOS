//! One bounded horizontal value projection for painting and pointer capture.
use crate::Rect;
/// Sliders need sub-value precision; their horizontal intent is distinct from
/// a page swipe. Vertical movement still belongs to the containing list.
pub const DRAG_SLOP: u32 = 3;
#[derive(Clone, Copy)]
pub struct SliderLayout {
    pub track: Rect,
    pub min: u8,
    pub max: u8,
}
impl SliderLayout {
    pub const fn new(track: Rect, min: u8, max: u8) -> Self {
        Self { track, min, max }
    }
    pub fn value(self, x: i32) -> u8 {
        let width = self.track.w.max(1);
        let range = i32::from(self.max.saturating_sub(self.min));
        (i32::from(self.min)
            + (x.saturating_sub(self.track.x).clamp(0, width) * range + width / 2) / width)
            as u8
    }
    pub fn x(self, value: u8) -> i32 {
        let range = i32::from(self.max.saturating_sub(self.min)).max(1);
        self.track.x
            + (i32::from(value.clamp(self.min, self.max) - self.min) * self.track.w.max(1)
                + range / 2)
                / range
    }
    pub fn thumb(self, value: u8) -> Rect {
        Rect::new(self.x(value) - 12, self.track.y - 10, 24, 24)
    }
    /// A 44-unit touch target around the drawn thumb. Grabbing its edge must
    /// not change the value before a drag; a tap elsewhere seeks on the track.
    fn grabs_thumb(self, x: i32, y: i32, origin: u8) -> bool {
        self.thumb(origin).inset(-10).contains(x, y)
    }
    pub fn pressed_value(self, x: i32, y: i32, origin: u8) -> u8 {
        if self.grabs_thumb(x, y, origin) {
            origin
        } else {
            self.value(x)
        }
    }
    /// The existing press owns the initial scalar and pointer position; no
    /// extra per-slider gesture state or mutable geometry is necessary.
    pub fn dragged_value(self, x: i32, down: (i32, i32), origin: u8) -> u8 {
        if self.grabs_thumb(down.0, down.1, origin) {
            self.value(self.x(origin).saturating_add(x.saturating_sub(down.0)))
        } else {
            self.value(x)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawn_thumb_round_trips_all_rgb_values_and_bounded_native_ranges() {
        for (min, max) in [(0, 255), (0, 100), (35, 100), (0, 4)] {
            for width in [max as i32 - min as i32, 376, 432] {
                let slider = SliderLayout::new(Rect::new(52, 180, width, 4), min, max);
                for value in min..=max {
                    assert_eq!(
                        slider.value(slider.x(value)),
                        value,
                        "drawn centre {value}, range {min}..={max}, width {width}"
                    );
                }
            }
        }
    }

    #[test]
    fn thumb_capture_keeps_the_finger_anchor_and_track_seeking_stays_absolute() {
        let slider = SliderLayout::new(Rect::new(52, 180, 376, 4), 0, 255);
        for origin in 0..=255 {
            for dx in [-20, -9, 0, 9, 20] {
                let down = (slider.x(origin) + dx, slider.track.y);
                assert_eq!(slider.pressed_value(down.0, down.1, origin), origin);
                for movement in [-500, -40, 0, 40, 500] {
                    assert_eq!(
                        slider.dragged_value(down.0 + movement, down, origin),
                        slider.value(slider.x(origin) + movement)
                    );
                }
            }
        }
        let down = (slider.track.x + 4, slider.track.y);
        assert_eq!(
            slider.pressed_value(down.0, down.1, 180),
            slider.value(down.0)
        );
        assert_eq!(slider.dragged_value(240, down, 180), slider.value(240));
    }
}
