//! Immutable output mappings for a persistent public rendering session.
//! Reuses the three inherited 800x1280 buffers. Six L3 pages + two guards
//! occupy 32 KiB in the existing gap before shader code; no framebuffer added.
use super::{
    arena::{self, Error, Memory},
    dma_image::Mismatch,
};
use crate::scanout::update::{BASE as PIXELS, FRAME_BYTES};
use gen_boot::Region;
use gen_graphics::submission::OUTPUTS;

pub const BASE: u64 = super::scanout_image::BASE;
pub const BYTES: usize = 32 * 1024;
pub const WORDS: usize = BYTES / 8;
pub const TABLES: [u64; 6] = [
    BASE + 4096,
    BASE + 8192,
    BASE + 12288,
    BASE + 16384,
    BASE + 20480,
    BASE + 24576,
];
pub const LOCK_ADDRESS: u32 = 23; // log2(16 MiB)-1, aligned at zero
pub const PIXEL_BASE: u64 = PIXELS as u64;
pub const PIXEL_WORDS: usize = FRAME_BYTES as usize * OUTPUTS / 8;
const _: () = assert!(BASE + BYTES as u64 == super::shader_code::BASE);
const _: () = assert!(OUTPUTS == 3);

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
        let pixels = Region::new(PIXEL_BASE, PIXEL_WORDS as u64 * 8).map_err(|_| Error::Bounds)?;
        if framebuffer.start != PIXEL_BASE || !framebuffer.contains(pixels) {
            return Err(Error::Bounds);
        }
        Ok(Self { _private: () })
    }
}
fn word(index: usize) -> u64 {
    if (512..3584).contains(&index) {
        let output = (index - 512) / 1024;
        let page = (index - 512) % 1024;
        if page < 1000 {
            (PIXEL_BASE + output as u64 * u64::from(FRAME_BYTES) + page as u64 * 4096)
                | (1 << 54)
                | 0xcd
        } else {
            arena::INVALID
        }
    } else {
        0x4f47454e_53545200 ^ index as u64
    }
}

pub struct Tables<'a, M: Memory> {
    memory: &'a mut M,
}
impl<'a, M: Memory> Tables<'a, M> {
    /// Cold preparation only, before this AS has been programmed. Does not
    /// touch a pixel or accept a free physical/virtual address.
    pub fn prepare(_claim: Arena, memory: &'a mut M) -> Result<Self, Error> {
        if memory.base() != BASE || memory.words() != WORDS {
            return Err(Error::Bounds);
        }
        for i in 0..WORDS {
            memory.write(i, word(i))?;
        }
        memory.publish();
        let mut result = Self { memory };
        if result.inspect()?.is_some() {
            return Err(Error::Changed);
        }
        Ok(result)
    }
    pub fn inspect(&mut self) -> Result<Option<Mismatch>, Error> {
        self.memory.publish();
        for i in 0..WORDS {
            let expected = word(i);
            let observed = self.memory.read(i)?;
            if expected != observed {
                return Ok(Some(Mismatch {
                    byte_offset: (BASE + i as u64 * 8) as u32,
                    expected,
                    observed,
                }));
            }
        }
        Ok(None)
    }
}

/// Public changing frame, deliberately distinct from the boot cover and every
/// preceding image. The native loop compares sampled pixels each time and all
/// pixels of the first/last frame rendered to each output.
pub fn colors(sequence: u64) -> [u32; 2] {
    let n = (sequence & 255) as u32;
    let rgb = 0x102040 ^ (n << 16) ^ ((n ^ 0x5a) << 8) ^ (n ^ 0xa5);
    [0xff000000 | rgb, 0xff000000 | (rgb ^ 0xffffff)]
}
pub fn pixel_word(sequence: u64, index: usize) -> u64 {
    let rgba = colors(sequence)[usize::from(index >= FRAME_BYTES as usize / 16)];
    let bgra = (rgba & 0xff00ff00) | ((rgba & 255) << 16) | ((rgba >> 16) & 255);
    u64::from(bgra) | (u64::from(bgra) << 32)
}
pub fn inspect_pixels(
    memory: &mut impl Memory,
    output: usize,
    sequence: u64,
    full: bool,
) -> Result<Option<Mismatch>, Error> {
    if memory.base() != PIXEL_BASE || memory.words() != PIXEL_WORDS || output >= OUTPUTS {
        return Err(Error::Bounds);
    }
    let words = FRAME_BYTES as usize / 8;
    memory.publish();
    let samples = [0, 399, words / 2 - 1, words / 2, words - 400, words - 1];
    let indices =
        (0..words)
            .take(if full { words } else { 0 })
            .chain(
                samples
                    .into_iter()
                    .take(if full { 0 } else { samples.len() }),
            );
    for index in indices {
        let at = output * words + index;
        let expected = pixel_word(sequence, index);
        let observed = memory.read(at)?;
        if observed != expected {
            return Ok(Some(Mismatch {
                byte_offset: (PIXEL_BASE + at as u64 * 8) as u32,
                expected,
                observed,
            }));
        }
    }
    Ok(None)
}
