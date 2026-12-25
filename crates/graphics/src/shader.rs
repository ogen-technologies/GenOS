//! Trusted compositor programs only. No application-provided shader entry point.
//! Native binaries must be built offline and authenticated by the image loader;
//! these checks establish compatibility, not authenticity of machine code.
use crate::GraphicsError as Error;

pub const ABI: u16 = 1;
pub const MAX_CODE_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    VirglTgsi,
    MaliMidgard { product: u16, revision: u16 },
    MaliBifrost { product: u16, revision: u16 },
}
impl Target {
    /// Decode the two candidate products, not the installed OS's renderer name.
    /// Recognition is not a claim that OGEN has a driver for that product.
    pub fn from_mali_id(id: u32) -> Result<Self, Error> {
        let product = (id >> 16) as u16;
        let revision = id as u16;
        // Bifrost model uses architecture-major and product-major nibbles.
        // Preserve ALL raw bits in Target so shader compatibility stays exact.
        // Reference: panfrost_model_cmp, upstream panfrost_device.h.
        match product {
            0x0860 => Ok(Self::MaliMidgard { product, revision }),
            _ if product & 0xf00f == 0x6000 => Ok(Self::MaliBifrost { product, revision }),
            _ => Err(Error::Unsupported),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Vertex,
    Fragment,
}

#[derive(Clone, Copy, Debug)]
pub struct Program<'a> {
    pub abi: u16,
    pub target: Target,
    pub stage: Stage,
    pub code: &'a [u8],
    pub entry: usize,
    pub scratch_bytes: usize,
}
impl Program<'_> {
    /// Called once before upload, outside the frame path. Physical GPU revision
    /// matching is deliberately exact until each erratum has been qualified.
    pub fn validate(&self, target: Target) -> Result<(), Error> {
        if self.abi != ABI || self.target != target {
            return Err(Error::Unsupported);
        }
        if self.code.is_empty() || self.code.len() > MAX_CODE_BYTES {
            return Err(Error::Capacity);
        }
        if self.entry >= self.code.len() || self.scratch_bytes != 0 {
            // No unowned spill/TLS allocation is allowed in compositor shaders.
            return Err(Error::Invalid);
        }
        match target {
            Target::VirglTgsi => {
                let prefix = match self.stage {
                    Stage::Vertex => b"VERT\n",
                    Stage::Fragment => b"FRAG\n",
                };
                if self.entry != 0
                    || !self.code.starts_with(prefix)
                    || self.code.contains(&0)
                    || self.code.len() >= 16 * 1024
                    || core::str::from_utf8(self.code).is_err()
                {
                    return Err(Error::Invalid);
                }
            }
            _ if !self.entry.is_multiple_of(16) || !self.code.len().is_multiple_of(16) => {
                return Err(Error::Invalid);
            }
            _ => {}
        }
        Ok(())
    }
}
