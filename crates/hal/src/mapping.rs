//! Exact low-address uniform mappings for the current ARM64 core. Full 2 MiB
//! interiors keep their fast block mapping; 4 KiB edges never expose neighbors.
use crate::Region;
pub const PAGE: usize = 4096;
pub const BLOCK: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub start: usize,
    pub bytes: usize,
}
pub struct Uniform {
    next: usize,
    end: usize,
}
impl Uniform {
    pub fn new(region: Region) -> Result<Self, &'static str> {
        let end = region.end().ok_or("mapping overflow")?;
        if region.size == 0
            || !region.start.is_multiple_of(PAGE)
            || !region.size.is_multiple_of(PAGE)
            || end as u64 > 0x1_0000_0000
        {
            return Err("invalid page mapping");
        }
        Ok(Self {
            next: region.start,
            end,
        })
    }
}
impl Iterator for Uniform {
    type Item = Chunk;
    fn next(&mut self) -> Option<Chunk> {
        if self.next == self.end {
            return None;
        }
        let bytes = if self.next.is_multiple_of(BLOCK) && self.end - self.next >= BLOCK {
            BLOCK
        } else {
            PAGE
        };
        let chunk = Chunk {
            start: self.next,
            bytes,
        };
        self.next += bytes;
        Some(chunk)
    }
}
