//! Shared values only. Authority and caller identity remain in the supervisor.
#![no_std]
#![forbid(unsafe_code)]
#[cfg(feature = "metadata")]
extern crate alloc;
pub mod actions;
pub mod authoring;
pub mod communication;
pub mod connectivity;
#[cfg(feature = "metadata")]
pub mod icons;
mod identity;
pub mod key_portfolio;
pub mod local_data;
mod manifest;
pub mod notifications;
mod permissions;
pub mod project_connections;
pub mod project_credentials;
pub mod project_review;
pub mod scene;
pub mod system;
pub mod tasks;
pub mod telephony;
pub mod telephony_request;
pub use identity::*;
pub use manifest::*;
pub use permissions::*;
pub const APP_CAPACITY: usize = 64;
/// Bounded supervisor-only encrypted desktop record (including launcher folders).
pub const DESKTOP_PREFERENCES_MAX_BYTES: usize = 4096;
pub const RESIDENT_CAPACITY: usize = 4;
pub const ABI_VERSION: u16 = 5;
/// Project packages opt in to the validated Studio program contract. Ordinary
/// native applications retain ABI_VERSION until they adopt a newer contract.
pub const PROJECT_ABI_VERSION: u16 = 6;
/// Retained UI presentations are independent of executable residency.
pub const PRESENTATION_CAPACITY: usize = 8;
pub const fn supported_abi(version: u16) -> bool {
    matches!(version, 2..=6)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppError {
    Invalid,
    Capacity,
    NotFound,
    StaleInstance,
    Denied,
    Locked,
    Unsupported,
    InvalidSignature,
    UntrustedPublisher,
    Downgrade,
    Busy,
    Storage,
    Authentication,
    AccountRequired,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Text<const N: usize> {
    bytes: [u8; N],
    len: usize,
}
impl<const N: usize> Default for Text<N> {
    fn default() -> Self {
        Self::EMPTY
    }
}
impl<const N: usize> Text<N> {
    pub const EMPTY: Self = Self {
        bytes: [0; N],
        len: 0,
    };
    pub const fn literal(value: &str) -> Self {
        let input = value.as_bytes();
        assert!(input.len() <= N);
        let mut text = Self::EMPTY;
        let mut i = 0;
        while i < input.len() {
            text.bytes[i] = input[i];
            i += 1;
        }
        text.len = input.len();
        text
    }
    pub fn new(value: &str) -> Result<Self, AppError> {
        if value.len() > N || value.chars().any(|c| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')) { return Err(AppError::Invalid); }
        Ok(Self::literal(value))
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).expect("validated UTF-8")
    }
    pub fn clear(&mut self) {
        use zeroize::Zeroize;
        self.bytes.zeroize();
        self.len = 0;
    }
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

pub mod store;

pub mod vector;
