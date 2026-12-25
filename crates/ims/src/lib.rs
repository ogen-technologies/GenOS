//! Bounded, transport-independent IMS signalling primitives.
//!
//! Digest proofs use actual UICC results; a parsed SIP success is never proof
//! of AKA, IPsec, or bearer admission. The resident owner binds each exchange
//! to its subscription generation and admitted access.
#![no_std]
#![forbid(unsafe_code)]
#[cfg(feature = "network")]
extern crate alloc;

#[cfg(all(target_arch = "aarch64", not(sha2_backend = "soft")))]
compile_error!(
    "gen-ims on ARM64 requires --cfg sha2_backend=\"soft\"; SIMD crypto is not admitted"
);

pub mod auth;
#[cfg(feature = "network")]
pub mod datagram;
pub mod dialog;
pub mod digest;
#[cfg(feature = "network")]
pub mod host;
#[cfg(feature = "network")]
pub mod link;
pub mod registration;
pub mod sdp;
pub mod security;
pub mod server;
pub mod sip;
pub mod sms;
pub mod transaction;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Capacity,
    Incomplete,
    Syntax,
    Duplicate,
    Unsupported,
    Missing,
    Stale,
    ClockRollback,
    Exhausted,
    Authentication,
    Expired,
    Replay,
}
