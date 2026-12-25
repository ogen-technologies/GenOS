//! Service-owned industrial protocol execution. UI/preview depend only on the
//! deterministic project runtime, never this network/credential boundary.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
pub mod admitted;
pub mod transport;
