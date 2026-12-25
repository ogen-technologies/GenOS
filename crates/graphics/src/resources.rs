//! Checked memory accounting, independent of host VirGL or physical GPU layout.
use crate::{GraphicsError as Error, MAX_GPU_BYTES};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Alpha8,
    Rgba8,
    /// Bytes in memory are B, G, R, A; distinct from RGBA shader values.
    Bgra8,
    Xrgb8,
}
impl Format {
    pub const fn bytes(self) -> usize {
        match self {
            Self::Alpha8 => 1,
            _ => 4,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Content {
    Public,
    Private { epoch: u64 },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceDescriptor {
    pub width: u32,
    pub height: u32,
    pub stride_bytes: usize,
    pub format: Format,
    pub content: Content,
}
impl SurfaceDescriptor {
    pub fn bytes(self, max_dimension: u32) -> Result<usize, Error> {
        if self.width == 0
            || self.height == 0
            || self.width > max_dimension
            || self.height > max_dimension
            || !self.stride_bytes.is_multiple_of(self.format.bytes())
            || self.stride_bytes
                < (self.width as usize)
                    .checked_mul(self.format.bytes())
                    .ok_or(Error::Capacity)?
        {
            return Err(Error::Invalid);
        }
        self.stride_bytes
            .checked_mul(self.height as usize)
            .ok_or(Error::Capacity)
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    limit: usize,
    used: usize,
}
impl Budget {
    pub fn new(owned_bytes: usize) -> Result<Self, Error> {
        if owned_bytes == 0 || owned_bytes > MAX_GPU_BYTES {
            return Err(Error::Capacity);
        }
        Ok(Self {
            limit: owned_bytes,
            used: 0,
        })
    }
    pub fn reserve(&mut self, bytes: usize) -> Result<(), Error> {
        let used = self
            .used
            .checked_add(bytes)
            .filter(|n| *n <= self.limit)
            .ok_or(Error::Capacity)?;
        self.used = used;
        Ok(())
    }
    pub const fn used(&self) -> usize {
        self.used
    }
}
