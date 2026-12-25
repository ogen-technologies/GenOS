//! Public geometry only: physical addresses belong to a reviewed BSP. Distinct
//! virtual/physical ownership and guards are checked before any page is mapped.
use crate::{Error, IMAGE_BYTES, MODEL_BYTES, PRIVATE_BYTES, STACK_BYTES};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Region {
    pub start: u64,
    pub bytes: u64,
}
impl Region {
    pub fn end(self) -> Result<u64, Error> {
        if self.bytes == 0 || !self.start.is_multiple_of(4096) || !self.bytes.is_multiple_of(4096) {
            return Err(Error::Invalid);
        }
        self.start.checked_add(self.bytes).ok_or(Error::Invalid)
    }
    pub fn contains(self, address: u64, bytes: u64) -> bool {
        bytes != 0
            && self.end().is_ok_and(|end| {
                address >= self.start && address.checked_add(bytes).is_some_and(|last| last <= end)
            })
    }
    pub fn overlaps(self, other: Self) -> Result<bool, Error> {
        Ok(self.start < other.end()? && other.start < self.end()?)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layout {
    pub image: Region,
    pub stack: Region,
    pub private: Region,
    pub model: Region,
}
impl Layout {
    pub fn validate(self) -> Result<(), Error> {
        let all = [self.image, self.stack, self.private, self.model];
        for (i, region) in all.iter().enumerate() {
            let end = region.end()?;
            if region.start < 4096 || end > 1 << 47 {
                return Err(Error::Invalid);
            }
            for other in &all[..i] {
                if region.overlaps(*other)? {
                    return Err(Error::Conflict);
                }
            }
        }
        if self.image.bytes > IMAGE_BYTES
            || self.stack.bytes != STACK_BYTES
            || self.private.bytes > PRIVATE_BYTES
            || self.model.bytes > MODEL_BYTES
        {
            return Err(Error::Limit);
        }
        let guard_before = Region {
            start: self.stack.start.checked_sub(4096).ok_or(Error::Invalid)?,
            bytes: 4096,
        };
        let guard_after = Region {
            start: self.stack.end()?,
            bytes: 4096,
        };
        for region in [self.image, self.private, self.model] {
            if region.overlaps(guard_before)? || region.overlaps(guard_after)? {
                return Err(Error::Conflict);
            }
        }
        Ok(())
    }
}
