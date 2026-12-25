//! Optional notification feedback. Consent, de-duplication and scheduling
//! belong to the supervisor; absent BSP implementations remain unavailable.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Capabilities {
    pub sound: bool,
    pub vibration: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cue {
    pub sound: bool,
    pub vibration: bool,
}
impl Cue {
    pub const fn admitted(self, capabilities: Capabilities) -> Self {
        Self {
            sound: self.sound && capabilities.sound,
            vibration: self.vibration && capabilities.vibration,
        }
    }
    pub const fn active(self) -> bool {
        self.sound || self.vibration
    }
}
