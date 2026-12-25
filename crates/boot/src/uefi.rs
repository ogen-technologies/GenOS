//! Versioned, bounded UEFI handoff. These declarations grant no installation
//! authority. A native BSP must verify every reservation before mapping it.
use crate::{Error, Region};
pub mod inference;
pub const MAGIC: [u8; 8] = *b"OGUEFI01";
/// Physical reservations are supplied by a signed BSP, never inferred from a
/// firmware report or embedded as a shared platform's hardware addresses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layout {
    pub handoff: u64,
    pub owned_start: u64,
    pub owned_end: u64,
}
impl Layout {
    pub fn validate(self) -> Result<(), Error> {
        if self.owned_start == 0
            || self.owned_end <= self.owned_start
            || !self.handoff.is_multiple_of(4096)
            || !self.owned_start.is_multiple_of(4096)
            || !self.owned_end.is_multiple_of(4096)
            || self.owned_end - self.owned_start > 512 * 1024 * 1024
            || self.handoff < self.owned_start
            || self
                .handoff
                .checked_add(core::mem::size_of::<Handoff>() as u64)
                .is_none_or(|end| end > self.owned_end)
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}
pub const MEMORY_CAPACITY: usize = 1024;
pub const SIGNING_CONTEXT: &[u8] = b"ogen.kernel.uefi.v1";
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Memory {
    pub kind: u32,
    pub reserved: u32,
    pub start: u64,
    pub pages: u64,
    pub attributes: u64,
}
impl Memory {
    pub fn region(self) -> Result<Region, Error> {
        Region::new(
            self.start,
            self.pages.checked_mul(4096).ok_or(Error::Invalid)?,
        )
    }
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Framebuffer {
    pub start: u64,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: u32,
}
impl Framebuffer {
    pub fn validate(self) -> Result<(), Error> {
        if !(640..=8192).contains(&self.width)
            || !(480..=8192).contains(&self.height)
            || self.stride < self.width
            || self.stride > 16384
            || self.format > 1
            || self.start == 0
            || !self.start.is_multiple_of(4096)
        {
            return Err(Error::Invalid);
        }
        let need = u64::from(self.stride)
            .checked_mul(u64::from(self.height))
            .and_then(|n| n.checked_mul(4))
            .ok_or(Error::Invalid)?;
        if need > self.bytes
            || self.bytes > 256 * 1024 * 1024
            || self.start.checked_add(self.bytes).is_none()
        {
            return Err(Error::Limit);
        }
        Ok(())
    }
}
#[repr(C)]
pub struct Handoff {
    pub magic: [u8; 8],
    pub version: u32,
    pub bytes: u32,
    pub owned_start: u64,
    pub owned_end: u64,
    pub framebuffer: Framebuffer,
    pub rsdp: u64,
    pub utc_seconds: u64,
    pub kernel_hash: [u8; 32],
    pub secure_boot: u8,
    pub setup_mode: u8,
    pub reserved: [u8; 6],
    pub memory_count: u32,
    pub descriptor_version: u32,
    pub memory: [Memory; MEMORY_CAPACITY],
}
impl Handoff {
    pub const fn empty(layout: Layout) -> Self {
        Self {
            magic: MAGIC,
            version: 1,
            bytes: core::mem::size_of::<Self>() as u32,
            owned_start: layout.owned_start,
            owned_end: layout.owned_end,
            framebuffer: Framebuffer {
                start: 0,
                bytes: 0,
                width: 0,
                height: 0,
                stride: 0,
                format: 0,
            },
            rsdp: 0,
            utc_seconds: 0,
            kernel_hash: [0; 32],
            secure_boot: 0,
            setup_mode: 0,
            reserved: [0; 6],
            memory_count: 0,
            descriptor_version: 1,
            memory: [Memory {
                kind: 0,
                reserved: 0,
                start: 0,
                pages: 0,
                attributes: 0,
            }; MEMORY_CAPACITY],
        }
    }
    pub fn validate_for(&self, layout: Layout) -> Result<(), Error> {
        layout.validate()?;
        if self.owned_start != layout.owned_start || self.owned_end != layout.owned_end {
            return Err(Error::Conflict);
        }
        self.validate()
    }
    pub fn validate(&self) -> Result<(), Error> {
        if self.magic != MAGIC
            || self.version != 1
            || self.bytes as usize != core::mem::size_of::<Self>()
            || self.memory_count == 0
            || self.memory_count as usize > MEMORY_CAPACITY
            || self.descriptor_version != 1
            || self.owned_start == 0
            || self.owned_end <= self.owned_start
            || !self.owned_start.is_multiple_of(4096)
            || !self.owned_end.is_multiple_of(4096)
            || self.owned_end - self.owned_start > 512 * 1024 * 1024
            || self.secure_boot > 1
            || self.setup_mode > 1
            || self.secure_boot + self.setup_mode > 1
            || self.reserved != [0; 6]
        {
            return Err(Error::Invalid);
        }
        self.framebuffer.validate()?;
        let owned = Region::new(self.owned_start, self.owned_end - self.owned_start)?;
        if self.framebuffer.start < self.owned_end
            && self.owned_start < self.framebuffer.start + self.framebuffer.bytes
        {
            return Err(Error::Conflict);
        }
        let mut covered = 0u64;
        for (i, m) in self.memory[..self.memory_count as usize].iter().enumerate() {
            let r = m.region()?;
            if m.reserved != 0 || !m.start.is_multiple_of(4096) {
                return Err(Error::Invalid);
            }
            for p in &self.memory[..i] {
                let p = p.region()?;
                if r.start < p.start + p.size && p.start < r.start + r.size {
                    return Err(Error::Conflict);
                }
            }
            let start = r.start.max(owned.start);
            let end = (r.start + r.size).min(owned.start + owned.size);
            if start < end {
                if m.kind != 2 || m.attributes & (1 << 63) != 0 {
                    return Err(Error::Conflict);
                }
                covered = covered.checked_add(end - start).ok_or(Error::Invalid)?;
            }
        }
        if covered != owned.size {
            return Err(Error::Missing);
        }
        Ok(())
    }
}
pub fn transcript(length: u64, digest: [u8; 32]) -> [u8; 48] {
    let mut m = [0; 48];
    m[..8].copy_from_slice(&62u64.to_le_bytes());
    m[8..16].copy_from_slice(&length.to_le_bytes());
    m[16..].copy_from_slice(&digest);
    m
}
