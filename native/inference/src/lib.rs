//! Bounded inference leases and capsule memory contracts. No model output grants
//! authority; platform isolation and source/model admission remain prerequisites.
#![no_std]
#![forbid(unsafe_code)]

pub mod audio;
pub mod capsule;
pub mod memory;
pub mod model;
pub mod request;
pub mod worker;

pub const ABI: u32 = 1;
pub const MAX_STEP_US: u64 = 5_000;
pub const IMAGE_BYTES: u64 = 32 * 1024 * 1024;
pub const STACK_BYTES: u64 = 256 * 1024;
pub const MODEL_BYTES: u64 = 1536 * 1024 * 1024;
pub const PRIVATE_BYTES: u64 = 1024 * 1024 * 1024;
pub const INPUT_BYTES: usize = 16 * 1024;
pub const OUTPUT_BYTES: usize = 16 * 1024;
pub const GRAMMAR_BYTES: usize = 256 * 1024;

/// Erase a private transfer buffer, including error paths in host lab tooling.
pub fn erase_private_bytes(bytes: &mut [u8]) {
    use zeroize::Zeroize;
    bytes.zeroize();
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    Limit,
    Conflict,
    Busy,
    Revoked,
    Expired,
    Unsupported,
}
