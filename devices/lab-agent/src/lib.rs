//! Reusable native Device Lab protocols. No MMIO, allocator, UI or OS policy.
//! Board adapters supply proven samples; calibration never grants capabilities.
#![no_std]
#![forbid(unsafe_code)]
pub mod calibration;
pub mod pixels;
pub mod pointer;
pub mod runtime;
pub mod scene;
pub mod storage;
pub mod storage_fixture;
pub mod storage_volume;
