//! The gesture target always exists. Its visual hint is contextual, not a timer
//! that continuously invalidates Home or changes the input safe area.
use super::*;
const HOLD_MS: u64 = 2000;
const FADE_MS: u64 = 450;
impl UiState {
    pub(super) fn note_interaction(&mut self, now: u64) {
        self.device.active_at = now;
        if self.navigation_available() {
            self.navigation_interaction = Some(now);
        }
    }
    pub fn navigation_indicator_opacity(&self, now: u64) -> u8 {
        if !self.navigation_available() {
            return 0;
        }
        if self.foreground_window().is_some() {
            return 175;
        }
        let Some(last) = self.navigation_interaction else {
            return 0;
        };
        if self.interacting() {
            return 175;
        }
        let elapsed = now.saturating_sub(last);
        if elapsed <= HOLD_MS {
            return 175;
        }
        if self.reduced_motion || elapsed >= HOLD_MS + FADE_MS {
            return 0;
        }
        let p = super::pager::ease(elapsed - HOLD_MS, FADE_MS);
        (175 * (1024 - p) / 1024) as u8
    }
    pub(crate) fn navigation_hint_changed(&self, now: u64) -> bool {
        self.navigation_indicator_opacity(now) != self.navigation_indicator_opacity(self.last_frame)
    }
}
