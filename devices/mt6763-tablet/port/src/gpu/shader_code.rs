//! Boot-only trusted fragment code. Exclusive NC CPU arena, RX GPU leaf.
//! No application input, spill area, executable data page or automatic release.
use super::arena::{self, Error, Memory};
use gen_boot::Region;
use gen_graphics::shader::{ABI, Program, Stage, Target};

pub const BASE: u64 = 0x48020000;
pub const BYTES: usize = 12 * 1024;
pub const WORDS: usize = BYTES / 8;
pub const SAMPLED_BYTES: usize = 16 * 1024;
pub const DATA_PA: u64 = BASE + 8192;
pub const DATA_VA: u64 = 0x101000;
pub const CODE_PA: u64 = BASE + 4096;
pub const CODE_VA: u64 = 0x103000;
pub const CODE: &[u8; 192] = include_bytes!("shaders/diagnostic-flat.bin");
// Legacy leaf: valid, MEMATTR[3], read; write and NX are both absent.
pub(super) const LEAF: u64 = CODE_PA | 0x4d;
pub(super) const DATA_LEAF: u64 = DATA_PA | (1 << 54) | 0x4d;
pub const SAMPLED_CODE: &[u8; 192] = include_bytes!("shaders/diagnostic-sampled.bin");
pub struct Embedded {
    pub offset: usize,
    pub code: &'static [u8],
}
const FLAT_PROGRAMS: &[Embedded] = &[Embedded {
    offset: 0,
    code: CODE,
}];
const SAMPLED_PROGRAMS: &[Embedded] = &[Embedded {
    offset: 0,
    code: SAMPLED_CODE,
}];
const EFFECT_PROGRAMS: &[Embedded] = &[
    Embedded {
        offset: 0,
        code: include_bytes!("shaders/layer.frag.bin"),
    },
    Embedded {
        offset: 512,
        code: include_bytes!("shaders/blur.frag.bin"),
    },
];
const MATERIAL_PROGRAMS: &[Embedded] = &[
    Embedded {
        offset: 0,
        code: include_bytes!("shaders/ui.frag.bin"),
    },
    Embedded {
        offset: 1984,
        // Frozen qualification fixture, not the current runtime optical model.
        code: include_bytes!("shaders/glass.frag.bin"),
    },
];
const VERTEX_PROGRAMS: &[Embedded] = &[Embedded {
    offset: 0,
    code: include_bytes!("shaders/ui.vert.bin"),
}];
const RASTER_PROGRAMS: &[Embedded] = &[
    Embedded {
        offset: 0,
        code: include_bytes!("shaders/ui.vert.bin"),
    },
    Embedded {
        offset: 1536,
        code: include_bytes!("shaders/ui.frag.bin"),
    },
];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Flat,
    Sampled,
    Effects,
    Materials,
    Vertex,
    Raster,
}
impl Kind {
    pub const fn bytes(self) -> usize {
        if matches!(self, Self::Raster) {
            super::raster_image::BYTES
        } else if matches!(self, Self::Flat) {
            BYTES
        } else {
            SAMPLED_BYTES
        }
    }
    pub const fn programs(self) -> &'static [Embedded] {
        match self {
            Self::Flat => FLAT_PROGRAMS,
            Self::Sampled => SAMPLED_PROGRAMS,
            Self::Effects => EFFECT_PROGRAMS,
            Self::Materials => MATERIAL_PROGRAMS,
            Self::Vertex => VERTEX_PROGRAMS,
            Self::Raster => RASTER_PROGRAMS,
        }
    }
    pub fn code_bytes(self) -> usize {
        self.programs().iter().map(|p| p.code.len()).sum()
    }
    pub const fn has_source(self) -> bool {
        !matches!(self, Self::Flat)
    }
}

pub struct Arena {
    kind: Kind,
}
impl Arena {
    pub fn claim(owner: Region, occupied: impl IntoIterator<Item = Region>) -> Result<Self, Error> {
        Self::claim_kind(owner, occupied, Kind::Flat)
    }
    pub fn claim_kind(
        owner: Region,
        occupied: impl IntoIterator<Item = Region>,
        kind: Kind,
    ) -> Result<Self, Error> {
        arena::validate_claim(owner, occupied, BASE, kind.bytes())?;
        Ok(Self { kind })
    }
}
pub struct Image<'a, M: Memory> {
    memory: &'a mut M,
    kind: Kind,
    retired_heap: Option<[u64; 2]>,
}
impl<'a, M: Memory> Image<'a, M> {
    pub fn prepare(claim: Arena, memory: &'a mut M, gpu_id: u32) -> Result<Self, Error> {
        let kind = claim.kind;
        if memory.base() != BASE || memory.words() != kind.bytes() / 8 {
            return Err(Error::Bounds);
        }
        let target = Target::from_mali_id(gpu_id).map_err(|_| Error::Changed)?;
        let mut previous_end = 0;
        for program in kind.programs() {
            let end = program
                .offset
                .checked_add(program.code.len())
                .ok_or(Error::Bounds)?;
            if program.offset % 64 != 0 || program.offset < previous_end || end > 4096 {
                return Err(Error::Bounds);
            }
            previous_end = end;
            Program {
                abi: ABI,
                target: Target::MaliBifrost {
                    product: 0x60a0,
                    revision: 2,
                },
                stage: if kind == Kind::Vertex || (kind == Kind::Raster && program.offset == 0) {
                    Stage::Vertex
                } else {
                    Stage::Fragment
                },
                code: program.code,
                entry: 0,
                scratch_bytes: 0,
            }
            .validate(target)
            .map_err(|_| Error::Changed)?;
        }
        for i in 0..kind.bytes() / 8 {
            memory.write(i, expected(kind, i))?;
        }
        let mut image = Self {
            memory,
            kind,
            retired_heap: None,
        };
        image.verify()?;
        Ok(image)
    }
    pub(super) fn kind(&self) -> Kind {
        self.kind
    }
    pub fn verify(&mut self) -> Result<(), Error> {
        self.memory.publish();
        for i in 0..self.kind.bytes() / 8 {
            if self.memory.read(i)? != expected(self.kind, i) {
                return Err(Error::Changed);
            }
        }
        Ok(())
    }
    /// Only after all native jobs, AS and caches are retired. Mutable heap/state
    /// may change; immutable pages, outer guards and output padding stay exact.
    pub fn verify_retired(&mut self) -> Result<(), Error> {
        self.retired_heap = None;
        if self.kind != Kind::Raster {
            return self.verify();
        }
        use super::raster_image as r;
        self.memory.publish();
        for i in 0..self.kind.bytes() / 8 {
            if (5 * 512..r::HEAP_END_PAGE * 512).contains(&i) {
                continue;
            }
            let expected = if (4 * 512..4 * 512 + 72).contains(&i) {
                r::output_word(i - 4 * 512)
            } else {
                expected(self.kind, i)
            };
            if self.memory.read(i)? != expected {
                return Err(Error::Changed);
            }
        }
        // Hardware-owned allocation cursors must remain within the explicitly
        // mapped heap. No OOM path grows or remaps this arena.
        let heap = r::workspace();
        let initial = heap.heap_words();
        if self.memory.read(5 * 512)? != initial[0] || self.memory.read(5 * 512 + 1)? != initial[1]
        {
            return Err(Error::Changed);
        }
        let bottom = self.memory.read(5 * 512 + 2)?;
        let top = self.memory.read(5 * 512 + 3)?;
        if bottom < r::HEAP_VA || bottom > top || top > r::HEAP_VA + r::HEAP_BYTES as u64 {
            return Err(Error::Bounds);
        }
        // Only the heap descriptor and context are GPU-owned on the state page.
        for n in 0..512 {
            if n < 4 || (8..32).contains(&n) {
                continue;
            }
            if self.memory.read(5 * 512 + n)? != expected(self.kind, 5 * 512 + n) {
                return Err(Error::Changed);
            }
        }
        self.retired_heap = Some([bottom, top]);
        Ok(())
    }
    /// Snapshot exists only after complete retirement and all guard checks.
    pub fn retired_heap(&self) -> Option<[u64; 2]> {
        self.retired_heap
    }
    // No Drop: an uncertain device keeps this reservation until the armed reset.
}
fn expected(kind: Kind, index: usize) -> u64 {
    for program in kind.programs() {
        if let Some(i) = index
            .checked_sub(512 + program.offset / 8)
            .filter(|i| *i < program.code.len() / 8)
        {
            return u64::from_le_bytes(program.code[i * 8..i * 8 + 8].try_into().unwrap());
        }
    }
    if kind.has_source() && (1024..1536).contains(&index) {
        if kind == Kind::Raster {
            super::raster_image::source_word(index - 1024)
        } else if kind == Kind::Vertex {
            super::vertex_image::source_word(index - 1024)
        } else if kind == Kind::Materials {
            super::materials_image::source_word(index - 1024)
        } else if kind == Kind::Effects {
            super::effects_image::source_word(index - 1024)
        } else {
            super::sampled_image::source_word(index - 1024)
        }
    } else if kind == Kind::Raster
        && (4 * 512..super::raster_image::HEAP_END_PAGE * 512).contains(&index)
    {
        use super::raster_image as r;
        if index / 512 == 5 {
            let w = r::workspace();
            let n = index % 512;
            if n < 4 {
                return w.heap_words()[n];
            }
            if (8..32).contains(&n) {
                return w.context_words()[n - 8];
            }
        }
        r::guard(index)
    } else {
        0x4f47454e_434f4445 ^ index as u64
    }
}
