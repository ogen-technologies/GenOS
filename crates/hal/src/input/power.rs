//! Short/held key recognition shared by BSPs. Physical debounce belongs to the
//! driver; a coalesced complete press must still work. Never auto-repeats.
use crate::SystemButton;
#[derive(Default)]
pub struct PowerButton {
    pressed: Option<u64>,
    held: bool,
}
impl PowerButton {
    pub const HOLD_MS: u64 = 700;
    pub fn sample(&mut self, down: bool, now: u64) -> Option<SystemButton> {
        if down {
            if self.pressed.is_none() {
                self.pressed = Some(now);
                self.held = false;
            }
            self.poll(now)
        } else {
            let began = self.pressed.take()?;
            if core::mem::take(&mut self.held) {
                return None;
            }
            let duration = now.saturating_sub(began);
            if duration >= Self::HOLD_MS {
                Some(SystemButton::PowerMenu)
            } else {
                Some(SystemButton::Power)
            }
        }
    }
    pub fn poll(&mut self, now: u64) -> Option<SystemButton> {
        if !self.held
            && self
                .pressed
                .is_some_and(|at| now.saturating_sub(at) >= Self::HOLD_MS)
        {
            self.held = true;
            Some(SystemButton::PowerMenu)
        } else {
            None
        }
    }
    pub fn cancel(&mut self) {
        self.pressed = None;
        self.held = false;
    }
}
