//! Bounded, transport-independent cellular services and wire codecs.
//!
//! A command is an intention, never evidence of a connected radio, accepted
//! message, unlocked SIM, or active call. Only correlated backend events move
//! these states. BSPs own radio transports and expose their actual capabilities.
#![no_std]
#![forbid(unsafe_code)]

pub mod at;
pub mod carrier;
pub mod esim;
pub mod inbox;
pub mod mms;
pub mod modem;
pub mod outbox;
pub mod private_io;
pub mod reassembly;
pub mod service;
pub mod sms;
pub mod uicc;

pub use service::*;

/// Errors contain no subscriber identifiers, dialled numbers, or message text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Bounds,
    Invalid,
    Unsupported,
    Unavailable,
    Forbidden,
    Locked,
    SimLocked,
    NoService,
    Busy,
    Stale,
    Timeout,
    Rejected,
    OutcomeUnknown,
    Exhausted,
}

/// Bounded private text. Its `Debug` output deliberately omits its contents.
#[derive(Clone, Eq, PartialEq)]
pub struct Text<const N: usize> {
    bytes: [u8; N],
    len: usize,
}
impl<const N: usize> Text<N> {
    pub const fn empty() -> Self {
        Self {
            bytes: [0; N],
            len: 0,
        }
    }
    pub fn new(value: &str) -> Result<Self, Error> {
        if value.len() > N || value.chars().any(|c| c == '\0') {
            return Err(Error::Bounds);
        }
        let mut result = Self::empty();
        result.bytes[..value.len()].copy_from_slice(value.as_bytes());
        result.len = value.len();
        Ok(result)
    }
    pub fn as_str(&self) -> &str {
        // All mutation is through validated UTF-8 inputs.
        core::str::from_utf8(&self.bytes[..self.len]).expect("validated text")
    }
    pub fn push(&mut self, c: char) -> Result<(), Error> {
        let mut bytes = [0; 4];
        let value = c.encode_utf8(&mut bytes);
        let end = self.len.checked_add(value.len()).ok_or(Error::Bounds)?;
        if end > N || c == '\0' {
            return Err(Error::Bounds);
        }
        self.bytes[self.len..end].copy_from_slice(value.as_bytes());
        self.len = end;
        Ok(())
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn len(&self) -> usize {
        self.len
    }
}
impl<const N: usize> Default for Text<N> {
    fn default() -> Self {
        Self::empty()
    }
}
impl<const N: usize> core::fmt::Debug for Text<N> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Text")
            .field("bytes", &self.len)
            .finish_non_exhaustive()
    }
}
impl<const N: usize> Drop for Text<N> {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.bytes.zeroize();
        self.len.zeroize();
    }
}
