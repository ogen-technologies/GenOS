//! Signed system releases and recoverable updates, outside the graphics cadence.
//! Metadata authenticity is not a hardware admission or secure-boot claim.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
pub mod metadata;
pub mod transaction;
use alloc::string::String;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const IMAGE_LIMIT: u64 = 128 * 1024 * 1024;
pub const CHUNK_BYTES: usize = 64 * 1024;
pub const SIGNING_CONTEXT: &[u8] = b"ogen.system-update.tuf.v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    Capacity,
    Signature,
    Expired,
    Rollback,
    Compatibility,
    State,
    Storage,
    Consent,
}
impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for Error {}
pub fn sha256(input: &[u8]) -> [u8; 32] {
    Sha256::digest(input).into()
}
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        result.push(DIGITS[(b >> 4) as usize] as char);
        result.push(DIGITS[(b & 15) as usize] as char);
    }
    result
}
pub fn unhex<const N: usize>(text: &str) -> Result<[u8; N], Error> {
    if text.len() != N * 2 {
        return Err(Error::Invalid);
    }
    let mut out = [0; N];
    fn digit(b: u8) -> Result<u8, Error> {
        match b {
            b'0'..=b'9' => Ok(b - b'0'),
            b'a'..=b'f' => Ok(b - b'a' + 10),
            _ => Err(Error::Invalid),
        }
    }
    for (slot, pair) in out.iter_mut().zip(text.as_bytes().chunks_exact(2)) {
        *slot = digit(pair[0])? * 16 + digit(pair[1])?;
    }
    Ok(out)
}
pub fn identifier(value: &str) -> bool {
    value
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && value.len() <= 96
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-_".contains(&b))
}
fn semver(value: &str) -> bool {
    if value.len() > 64 {
        return false;
    }
    let mut parts = value.splitn(2, '+');
    let base = parts.next().unwrap_or("");
    if parts.next().is_some_and(|v| {
        !v.split('.')
            .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    }) {
        return false;
    }
    let mut pieces = base.splitn(2, '-');
    let core = pieces.next().unwrap_or("");
    if pieces.next().is_some_and(|v| {
        !v.split('.').all(|s| {
            !s.is_empty()
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && !(s.len() > 1 && s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit()))
        })
    }) {
        return false;
    }
    let numbers: alloc::vec::Vec<_> = core.split('.').collect();
    numbers.len() == 3
        && numbers.iter().all(|s| {
            !(s.is_empty() || s.len() > 1 && s.starts_with('0'))
                && s.bytes().all(|b| b.is_ascii_digit())
                && s.parse::<u32>().is_ok()
        })
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub schema: u32,
    pub os_version: String,
    pub sequence: u64,
    pub device: String,
    pub variant: String,
    pub architecture: String,
    pub bsp_revision: String,
    pub source_sha256: String,
    pub configuration_sha256: String,
    pub toolchain_sha256: String,
    pub firmware_sha256: alloc::vec::Vec<String>,
    pub data_schema: u32,
    pub rollback_data_schema: u32,
    pub provisioning_abi: u32,
    pub scope: String,
}
impl Release {
    pub fn validate(&self) -> Result<(), Error> {
        if self.schema != 1
            || !semver(&self.os_version)
            || self.sequence == 0
            || self.sequence > 9_007_199_254_740_991
            || !identifier(&self.device)
            || !identifier(&self.variant)
            || !identifier(&self.bsp_revision)
            || !matches!(self.architecture.as_str(), "aarch64" | "x86_64" | "riscv64")
            || self.scope != "target"
            || self.firmware_sha256.len() > 16
            || self.data_schema == 0
            || self.rollback_data_schema != self.data_schema
            || self.provisioning_abi == 0
        {
            return Err(Error::Compatibility);
        }
        for hash in [
            &self.source_sha256,
            &self.configuration_sha256,
            &self.toolchain_sha256,
        ]
        .into_iter()
        .chain(self.firmware_sha256.iter())
        {
            unhex::<32>(hash)?;
        }
        Ok(())
    }
    pub fn compatible(&self, installed: &Self, firmware: &str) -> Result<(), Error> {
        self.validate()?;
        installed.validate()?;
        if self.device != installed.device
            || self.variant != installed.variant
            || self.architecture != installed.architecture
            || self.sequence <= installed.sequence
            || self.data_schema != installed.data_schema
            || self.provisioning_abi != installed.provisioning_abi
            || (!self.firmware_sha256.is_empty()
                && !self.firmware_sha256.iter().any(|h| h == firmware))
        {
            return Err(Error::Compatibility);
        }
        Ok(())
    }
}
