//! Closed public GPU-to-OVL mapping. Two guarded L3 tables map exactly the
//! existing third display buffer. No private pixels, arbitrary PA or allocation.
use super::{
    arena::{self, Error, Memory},
    bifrost::{ClearFramebuffer, ClearRequest, GPU_ID, GpuRange},
    dma_image::{JOB_VA, Mismatch},
};
use crate::scanout::update::{FRAME_BYTES, SPARE, Topology};
use gen_boot::Region;
use gen_graphics::resources::{Content, Format, SurfaceDescriptor};

pub const BASE: u64 = 0x48018000;
pub const BYTES: usize = 16 * 1024;
pub const WORDS: usize = BYTES / 8;
pub const TABLES: [u64; 2] = [BASE + 4096, BASE + 8192];
pub const PIXEL_VA: u64 = 0x400000;
pub const PIXEL_BASE: u64 = SPARE as u64;
pub const PIXEL_BYTES: usize = FRAME_BYTES as usize;
pub const PIXEL_WORDS: usize = PIXEL_BYTES / 8;
pub const PAGES: usize = PIXEL_BYTES / 4096;
// AS LOCKADDR: an aligned 8 MiB range covers commands and the sparse output.
// Lock extent is not a mapping: all holes and tail leaves stay invalid.
pub const LOCK_ADDRESS: u32 = 22;
pub const TRACE_RECORDS: usize = 12;
pub const COLORS_RGBA: [u32; 2] = [0xffd9b236, 0xff375edb];
pub const COLORS_BGRA: [u32; 2] = [0xff36b2d9, 0xffdb5e37];
const LEAF: u64 = (1 << 54) | 0xcd; // RW, NX; same measured MEMATTR as DMA
const HALF_BYTES: usize = PIXEL_BYTES / 2;
const _: () = assert!(PAGES == 1000 && PAGES < 1024);
const _: () = assert!(BASE == super::dma_image::BASE + super::dma_image::BYTES as u64);
const _: () = assert!(BASE + BYTES as u64 <= super::shader_code::BASE);

pub struct Arena {
    _private: (),
}
impl Arena {
    pub fn claim(
        owner: Region,
        occupied: impl IntoIterator<Item = Region>,
        framebuffer: Region,
    ) -> Result<Self, Error> {
        arena::validate_claim(owner, occupied, BASE, BYTES)?;
        let pixels = Region::new(PIXEL_BASE, PIXEL_BYTES as u64).map_err(|_| Error::Bounds)?;
        if !framebuffer.contains(pixels) || framebuffer.start != crate::scanout::update::BASE as u64
        {
            return Err(Error::Bounds);
        }
        Ok(Self { _private: () })
    }
}

pub(super) struct Batch([ClearFramebuffer; 2]);
impl Batch {
    pub(super) fn new() -> Result<Self, Error> {
        Self::for_output(0, COLORS_RGBA)
    }
    pub(super) fn for_output(output: usize, colors: [u32; 2]) -> Result<Self, Error> {
        if output >= gen_graphics::submission::OUTPUTS {
            return Err(Error::Bounds);
        }
        let commands = GpuRange::new(JOB_VA, 4096).map_err(|_| Error::Bounds)?;
        let pixels = GpuRange::new(PIXEL_VA + output as u64 * 0x400000, PIXEL_BYTES)
            .map_err(|_| Error::Bounds)?;
        let encode = |i: usize| {
            ClearFramebuffer::new(
                GPU_ID,
                pixels,
                commands,
                ClearRequest {
                    surface: SurfaceDescriptor {
                        width: 800,
                        height: 640,
                        stride_bytes: 3200,
                        format: Format::Bgra8,
                        content: Content::Public,
                    },
                    pixel_offset: i * HALF_BYTES,
                    framebuffer_offset: 256 + i * 256,
                    sample_offset: 1024,
                    rgba8: colors[i],
                },
            )
            .map_err(|_| Error::Bounds)
        };
        Ok(Self([encode(0)?, encode(1)?]))
    }
    pub(super) fn fragment_word(&self, job: usize, within: usize) -> Option<u64> {
        self.0.get(job)?.fragment_payload().get(within).copied()
    }
    pub(super) fn descriptor_word(&self, within: usize) -> Option<u64> {
        for (i, fb) in self.0.iter().enumerate() {
            if let Some(value) = within
                .checked_sub(32 + i * 32)
                .and_then(|n| fb.words().get(n))
            {
                return Some(*value);
            }
        }
        match within {
            128 | 144 => Some(0x00800080),
            129..=159 => Some(0),
            _ => None,
        }
    }
}

fn table_word(index: usize) -> u64 {
    if (512..1536).contains(&index) {
        let page = index - 512;
        if page < PAGES {
            (PIXEL_BASE + page as u64 * 4096) | LEAF
        } else {
            arena::INVALID
        }
    } else {
        0x4f47454e_53434e00 ^ index as u64
    }
}
pub(super) const fn pixel_word(index: usize, complete: bool) -> u64 {
    let c = COLORS_BGRA[index / (PIXEL_WORDS / 2)];
    let pair = c as u64 | ((c as u64) << 32);
    if complete { pair } else { !pair }
}

/// Lifetime-exclusive volatile views. The BSP must not draw in this spare while
/// it belongs to the GPU. No Drop wipe: uncertain DMA keeps all pages reserved.
pub struct Image<'a, T: Memory, P: Memory> {
    tables: &'a mut T,
    pixels: &'a mut P,
}
impl<'a, T: Memory, P: Memory> Image<'a, T, P> {
    pub fn prepare(
        _arena: Arena,
        _topology: Topology,
        tables: &'a mut T,
        pixels: &'a mut P,
    ) -> Result<Self, Error> {
        if tables.base() != BASE
            || tables.words() != WORDS
            || pixels.base() != PIXEL_BASE
            || pixels.words() != PIXEL_WORDS
        {
            return Err(Error::Bounds);
        }
        for i in 0..WORDS {
            tables.write(i, table_word(i))?;
        }
        // Every word starts as the complement. A partial or zero-work GPU
        // success cannot be confused with the reference image.
        for i in 0..PIXEL_WORDS {
            pixels.write(i, pixel_word(i, false))?;
        }
        let mut image = Self { tables, pixels };
        if image.inspect(false)?.is_some() {
            return Err(Error::Changed);
        }
        Ok(image)
    }
    pub(super) fn inspect(&mut self, complete: bool) -> Result<Option<Mismatch>, Error> {
        self.tables.publish();
        self.pixels.publish();
        for i in 0..WORDS {
            let expected = table_word(i);
            let observed = self.tables.read(i)?;
            if observed != expected {
                return Ok(Some(Mismatch {
                    byte_offset: (BASE + i as u64 * 8) as u32,
                    expected,
                    observed,
                }));
            }
        }
        for i in 0..PIXEL_WORDS {
            let expected = pixel_word(i, complete);
            let observed = self.pixels.read(i)?;
            if observed != expected {
                return Ok(Some(Mismatch {
                    byte_offset: (PIXEL_BASE + i as u64 * 8) as u32,
                    expected,
                    observed,
                }));
            }
        }
        Ok(None)
    }
    pub(super) fn results(&mut self) -> Result<[u64; 2], Error> {
        self.pixels.publish();
        Ok([self.pixels.read(0)?, self.pixels.read(PIXEL_WORDS / 2)?])
    }
}
