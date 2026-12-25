//! Bounded firmware data decoding. No MMIO, allocation or device selection.
#![no_std]
#![forbid(unsafe_code)]

pub mod acpi;
pub mod fdt;
pub mod supervision;
pub mod trace;
pub mod uefi;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Truncated,
    Invalid,
    Limit,
    Missing,
    Conflict,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub start: u64,
    pub size: u64,
}
impl Region {
    pub fn new(start: u64, size: u64) -> Result<Self, Error> {
        if size == 0 || start.checked_add(size).is_none() {
            return Err(Error::Invalid);
        }
        Ok(Self { start, size })
    }
    pub fn contains(self, other: Self) -> bool {
        matches!((self.start.checked_add(self.size), other.start.checked_add(other.size)),
            (Some(end), Some(other_end)) if self.start <= other.start && other_end <= end)
    }
}

pub fn be32(bytes: &[u8]) -> Result<u32, Error> {
    Ok(u32::from_be_bytes(
        bytes.try_into().map_err(|_| Error::Truncated)?,
    ))
}

pub fn reg64(bytes: &[u8]) -> Result<Region, Error> {
    if bytes.len() != 16 {
        return Err(Error::Invalid);
    }
    Region::new(
        u64::from_be_bytes(bytes[..8].try_into().unwrap()),
        u64::from_be_bytes(bytes[8..].try_into().unwrap()),
    )
}
