//! Optional inference reservation extension. Handoff v1 stays byte-for-byte
//! unchanged; normal profiles neither reserve nor consume these high pages.
use super::Handoff;
use crate::{Error, Region};
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Reservations {
    pub image_start: u64,
    pub image_bytes: u64,
    pub private_start: u64,
    pub private_bytes: u64,
    pub model_start: u64,
    pub model_bytes: u64,
}
impl Reservations {
    pub fn regions(self) -> Result<[Region; 3], Error> {
        Ok([
            Region::new(self.image_start, self.image_bytes)?,
            Region::new(self.private_start, self.private_bytes)?,
            Region::new(self.model_start, self.model_bytes)?,
        ])
    }
    pub fn validate(self, handoff: &Handoff, require_owned: bool) -> Result<(), Error> {
        if self.image_bytes != 36 * 1024 * 1024
            || self.private_bytes != 1024 * 1024 * 1024
            || self.model_bytes == 0
            || self.model_bytes > 1536 * 1024 * 1024
        {
            return Err(Error::Limit);
        }
        let regions = self.regions()?;
        for (i, r) in regions.iter().enumerate() {
            if r.start < 1u64 << 32
                || !r.start.is_multiple_of(4096)
                || !r.size.is_multiple_of(4096)
                || r.start + r.size > 1u64 << 47
            {
                return Err(Error::Invalid);
            }
            for old in &regions[..i] {
                if r.start < old.start + old.size && old.start < r.start + r.size {
                    return Err(Error::Conflict);
                }
            }
            if r.start < handoff.owned_end && handoff.owned_start < r.start + r.size {
                return Err(Error::Conflict);
            }
            if r.start < handoff.framebuffer.start + handoff.framebuffer.bytes
                && handoff.framebuffer.start < r.start + r.size
            {
                return Err(Error::Conflict);
            }
            if require_owned {
                let mut covered = 0u64;
                for descriptor in &handoff.memory[..handoff.memory_count as usize] {
                    let memory = descriptor.region()?;
                    let start = memory.start.max(r.start);
                    let end = (memory.start + memory.size).min(r.start + r.size);
                    if start < end {
                        if descriptor.kind != 2 || descriptor.attributes & (1 << 63) != 0 {
                            return Err(Error::Conflict);
                        }
                        covered = covered.checked_add(end - start).ok_or(Error::Invalid)?;
                    }
                }
                if covered != r.size {
                    return Err(Error::Invalid);
                }
            }
        }
        Ok(())
    }
}
#[repr(C)]
pub struct Extension {
    pub magic: [u8; 8],
    pub version: u32,
    pub bytes: u32,
    pub reservations: Reservations,
    pub kernel_hash: [u8; 32],
}
impl Extension {
    pub const fn new(reservations: Reservations, kernel_hash: [u8; 32]) -> Self {
        Self {
            magic: *b"OGIA0001",
            version: 1,
            bytes: core::mem::size_of::<Self>() as u32,
            reservations,
            kernel_hash,
        }
    }
    pub fn validate(&self, handoff: &Handoff, expected: Reservations) -> Result<(), Error> {
        handoff.validate()?;
        if self.magic != *b"OGIA0001"
            || self.version != 1
            || self.bytes as usize != core::mem::size_of::<Self>()
            || self.reservations != expected
            || self.kernel_hash != handoff.kernel_hash
        {
            return Err(Error::Conflict);
        }
        self.reservations.validate(handoff, true)
    }
}
