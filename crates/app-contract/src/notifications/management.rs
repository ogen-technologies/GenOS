//! Supervisor-owned user preferences. Publishers cannot change this policy.
use super::{Origin, Token};
use crate::{AppError, AppId, Text};

pub const CHANNELS: usize = 16;
pub const MAX_GENERATION: u64 = (1u64 << 56) - 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChannelKey {
    pub application: AppId,
    pub channel: u16,
    pub generation: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Policy {
    pub enabled: bool,
    pub banner: bool,
    pub sound: bool,
    pub vibration: bool,
    pub on_lock: bool,
}
impl Policy {
    pub const DEFAULT: Self = Self {
        enabled: true,
        banner: true,
        sound: false,
        vibration: false,
        on_lock: true,
    };
    pub const fn bits(self) -> u8 {
        self.enabled as u8
            | (self.banner as u8) << 1
            | (self.sound as u8) << 2
            | (self.vibration as u8) << 3
            | (self.on_lock as u8) << 4
    }
    pub const fn from_bits(bits: u8) -> Option<Self> {
        if bits & !31 != 0 {
            return None;
        }
        Some(Self {
            enabled: bits & 1 != 0,
            banner: bits & 2 != 0,
            sound: bits & 4 != 0,
            vibration: bits & 8 != 0,
            on_lock: bits & 16 != 0,
        })
    }
}
#[derive(Clone)]
pub struct Channel {
    pub key: ChannelKey,
    pub label: Text<48>,
    pub subscribed: bool,
    pub sequence: u64,
    pub policy: Policy,
}
impl Drop for Channel {
    fn drop(&mut self) {
        self.label.clear();
    }
}
pub struct Projection {
    pub revision: u64,
    pub focus: bool,
    pub push: bool,
    pub system_policy: Policy,
    pub channels: [Option<Channel>; CHANNELS],
}
impl Default for Projection {
    fn default() -> Self {
        Self {
            revision: 0,
            focus: false,
            push: false,
            system_policy: Policy::DEFAULT,
            channels: core::array::from_fn(|_| None),
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Refresh,
    Dismiss(Token),
    Clear(Origin),
    SetPolicy(ChannelKey, Policy),
    Focus(bool),
    Push(bool),
    SystemPolicy(Policy),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    pub generation: u64,
    pub epoch: u64,
    pub revision: u64,
    pub command: Command,
}
/// Admission is separate from a durable background outcome. The caller's
/// instance, scope and ticket must be checked before exposing this value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Receipt {
    Queued,
    Committed { generation: u64 },
    Unchanged { generation: u64 },
    Rejected(AppError),
}
impl Receipt {
    pub const fn encode(self) -> u64 {
        match self {
            Self::Queued => 1 << 56,
            Self::Committed { generation } => (2 << 56) | (generation & MAX_GENERATION),
            Self::Unchanged { generation } => (3 << 56) | (generation & MAX_GENERATION),
            Self::Rejected(error) => {
                (4 << 56)
                    | match error {
                        AppError::Invalid => 1,
                        AppError::Capacity => 2,
                        AppError::NotFound => 3,
                        AppError::StaleInstance => 4,
                        AppError::Denied => 5,
                        AppError::Locked => 6,
                        AppError::Unsupported => 7,
                        AppError::InvalidSignature => 8,
                        AppError::UntrustedPublisher => 9,
                        AppError::Downgrade => 10,
                        AppError::Busy => 11,
                        AppError::Storage => 12,
                        AppError::Authentication => 13,
                        AppError::AccountRequired => 14,
                    }
            }
        }
    }
    pub const fn decode(value: u64) -> Option<Self> {
        let payload = value & MAX_GENERATION;
        match value >> 56 {
            1 if payload == 0 => Some(Self::Queued),
            2 => Some(Self::Committed {
                generation: payload,
            }),
            3 => Some(Self::Unchanged {
                generation: payload,
            }),
            4 => Some(Self::Rejected(match payload {
                1 => AppError::Invalid,
                2 => AppError::Capacity,
                3 => AppError::NotFound,
                4 => AppError::StaleInstance,
                5 => AppError::Denied,
                6 => AppError::Locked,
                7 => AppError::Unsupported,
                8 => AppError::InvalidSignature,
                9 => AppError::UntrustedPublisher,
                10 => AppError::Downgrade,
                11 => AppError::Busy,
                12 => AppError::Storage,
                13 => AppError::Authentication,
                14 => AppError::AccountRequired,
                _ => return None,
            })),
            _ => None,
        }
    }
}
