//! Cloud opt-in is separate from authentication and from disclosure consent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Profile {
    LocalOnly,
    CloudOptional,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CloudError {
    LocalOnly,
    NotConnected,
    ConsentRequired,
    Unavailable,
}
pub struct Account {
    profile: Profile,
    connected: bool,
}
impl Default for Account {
    fn default() -> Self {
        Self::new()
    }
}
impl Account {
    pub const fn new() -> Self {
        Self {
            profile: Profile::LocalOnly,
            connected: false,
        }
    }
    pub fn profile(&self) -> Profile {
        self.profile
    }
    pub fn connected(&self) -> bool {
        self.connected
    }
    pub fn set_profile(&mut self, profile: Profile) {
        self.profile = profile;
        if profile == Profile::LocalOnly {
            self.connected = false;
        }
    }
    /// Called only by a future authenticated account gateway, never by a widget.
    pub fn authenticated(&mut self) -> Result<(), CloudError> {
        if self.profile == Profile::LocalOnly {
            return Err(CloudError::LocalOnly);
        }
        self.connected = true;
        Ok(())
    }
    pub fn disconnect(&mut self) {
        self.connected = false;
    }
    pub fn authorize_query(&self, explicit_consent: bool) -> Result<(), CloudError> {
        if self.profile == Profile::LocalOnly {
            Err(CloudError::LocalOnly)
        } else if !self.connected {
            Err(CloudError::NotConnected)
        } else if !explicit_consent {
            Err(CloudError::ConsentRequired)
        } else {
            Ok(())
        }
    }
}
