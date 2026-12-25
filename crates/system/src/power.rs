//! System lifecycle intents. Presentation cannot grant a hardware capability.
pub mod charging;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Shutdown,
    Restart,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: u64,
    pub action: Action,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub shutdown: bool,
    pub restart: bool,
}
impl Capabilities {
    pub const NONE: Self = Self {
        shutdown: false,
        restart: false,
    };
    pub const BOTH: Self = Self {
        shutdown: true,
        restart: true,
    };
    pub fn supports(self, action: Action) -> bool {
        match action {
            Action::Shutdown => self.shutdown,
            Action::Restart => self.restart,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Unavailable,
    Storage,
    Firmware,
    ExternalPower,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum AutoLock {
    Seconds30 = 1,
    Minute = 2,
    #[default]
    TwoMinutes = 3,
    FiveMinutes = 4,
}
impl AutoLock {
    pub const fn milliseconds(self) -> u64 {
        match self {
            Self::Seconds30 => 30_000,
            Self::Minute => 60_000,
            Self::TwoMinutes => 120_000,
            Self::FiveMinutes => 300_000,
        }
    }
    pub fn decode(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::Seconds30),
            2 => Some(Self::Minute),
            3 => Some(Self::TwoMinutes),
            4 => Some(Self::FiveMinutes),
            _ => None,
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Seconds30 => Self::Minute,
            Self::Minute => Self::TwoMinutes,
            Self::TwoMinutes => Self::FiveMinutes,
            Self::FiveMinutes => Self::Seconds30,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Seconds30 => "30 s",
            Self::Minute => "1 min",
            Self::TwoMinutes => "2 min",
            Self::FiveMinutes => "5 min",
        }
    }
}
