//! One cold scene address space, constructed from an explicit RAM claim.
//! The CPU and GPU use the same ownership plan. GPU VA holes and guard pages
//! remain invalid; no framebuffer alias, app memory or physical allocator.
use super::{
    Binding, Demand, MAX_INSTANCES, TEXTURES,
    packets::{Arena, Usage},
};
use crate::{
    gpu::{
        arena::{self, Memory},
        bifrost::{GPU_ID, GpuRange},
        cache::SCENE_ADDRESS_BYTES,
        programs::{CODE_BYTES, Library},
    },
    scanout::update::{BASE as PANEL_BASE, FRAME_BYTES},
};
use gen_boot::Region;
use gen_graphics::{
    GraphicsError as Error, ImageId, MAX_COMMANDS,
    batch::{WHITE, texture_key},
    resources::{Content, Format, SurfaceDescriptor},
    submission::OUTPUTS,
};
use gen_hal::viewport::Viewport;

const PAGE: u64 = 4096;
const L3_SPAN: u64 = 512 * PAGE;
const TABLE_WORDS: usize = 512;
const PANEL: [u32; 2] = [800, 1280];
const MAX_MAPPINGS: usize = TEXTURES + OUTPUTS + 5;
const _: () = assert!(FRAME_BYTES == PANEL[0] * PANEL[1] * 4);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    Commands,
    Inputs,
    Varyings,
    TilerHeap,
    Code,
    Texture(usize),
    Output(usize),
}

impl Use {
    pub const fn contains_scene_data(self) -> bool {
        !matches!(self, Self::Code | Self::Texture(1 | 4 | 5 | 8))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mapping {
    pub purpose: Use,
    pub physical: Region,
    pub virtual_start: u64,
}

impl Mapping {
    fn end(self) -> u64 {
        self.virtual_start + self.physical.size
    }
    fn flags(self) -> u64 {
        const READ: u64 = 0x4d;
        const WRITE: u64 = 0x80;
        const NO_EXECUTE: u64 = 1 << 54;
        // G71's inner domain covers its vertex, tiler and fragment engines.
        // Their mutable scene data must be visible during a job chain, not
        // only after the terminal cache drain. The original PTE constructor
        // maps KBASE_REG_SHARE_IN to SH=3; public pixel comparison 13 confirms
        // this fixes missing interleaved draws and retained UI transitions.
        // This does not enable CPU snooping or replace ownership/cache fences.
        const GPU_INNER_SHAREABLE: u64 = 3 << 8;
        match self.purpose {
            Use::Code => READ,
            Use::Inputs | Use::Texture(1 | 4 | 5 | 8) => READ | NO_EXECUTE,
            _ => READ | WRITE | NO_EXECUTE | GPU_INNER_SHAREABLE,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Configuration {
    pub logical: [u32; 2],
    pub atlas: [u32; 2],
    pub logo: u32,
    pub demand: Demand,
    pub tiler_heap_bytes: usize,
}

pub struct Layout {
    owned: Region,
    tables: Region,
    l3_pages: usize,
    maps: Maps,
    textures: [Option<Binding>; TEXTURES],
    outputs: [Binding; OUTPUTS],
    arena: Arena,
    programs: Library,
    demand: Demand,
}

pub struct StagedTables {
    pub(super) root: u32,
    pub(super) commands: Mapping,
}

impl Layout {
    /// `owner` must be an established physical reservation. `available` is
    /// the candidate subregion. `occupied` includes live firmware and CPU
    /// claims. This validates the whole scene before any PTE or pixel write.
    pub fn claim_public(
        owner: Region,
        available: Region,
        occupied: impl IntoIterator<Item = Region>,
        inherited: Region,
        config: Configuration,
    ) -> Result<Self, Error> {
        let outputs = Region::new(
            u64::from(PANEL_BASE),
            u64::from(FRAME_BYTES) * OUTPUTS as u64,
        )
        .map_err(|_| Error::Invalid)?;
        if inherited.start != outputs.start
            || !inherited.contains(outputs)
            || available.start == 0
            || !available.start.is_multiple_of(PAGE)
            || ![config.logical, config.atlas, [config.logo; 2]]
                .into_iter()
                .flatten()
                .all(|n| (1..=4096).contains(&n))
        {
            return Err(Error::Invalid);
        }
        let demand = config.demand;
        if demand.passes == 0
            || demand.passes > MAX_COMMANDS * 3
            || demand.draw_batches > MAX_INSTANCES
            || demand.instances > MAX_INSTANCES
            || demand.instance_bytes > MAX_INSTANCES * 128
            || demand.vertex_bytes > MAX_INSTANCES * 576
        {
            return Err(Error::Capacity);
        }
        let usage = Usage::new(demand)?;
        let [w, h] = config.logical.map(|n| n as usize);
        let viewport =
            Viewport::fit(PANEL[0] as usize, PANEL[1] as usize, w, h).ok_or(Error::Invalid)?;
        let physical = [viewport.width as u32, viewport.height as u32];
        let mut maps = Maps::new();
        let commands = maps.local(Use::Commands, usage.commands)?;
        let inputs = maps.local(Use::Inputs, usage.inputs)?;
        let varyings = maps.local(Use::Varyings, usage.varyings.max(PAGE as usize))?;
        let heap = maps.local(Use::TilerHeap, config.tiler_heap_bytes)?;
        let arena = Arena::new(commands, inputs, varyings, heap, config.tiler_heap_bytes)?;
        let programs = Library::new(GPU_ID, maps.local(Use::Code, CODE_BYTES)?)?;

        let mut textures = [None; TEXTURES];
        let mut texture = |id: ImageId, divisor, size, logical, format| -> Result<(), Error> {
            let key = texture_key(id, divisor)?;
            let surface = descriptor(size, format);
            let range = maps.local(Use::Texture(key), surface.bytes(4096)?)?;
            textures[key] = Some(Binding::new(range, 0, surface, logical)?);
            Ok(())
        };
        let logical = config.logical;
        texture(ImageId::WALLPAPER, 4, logical, logical, Format::Xrgb8)?;
        texture(ImageId::FONT, 4, config.atlas, config.atlas, Format::Alpha8)?;
        texture(ImageId::LOGO, 4, [config.logo; 2], [28; 2], Format::Rgba8)?;
        texture(WHITE, 4, [1; 2], [1; 2], Format::Rgba8)?;
        texture(ImageId::VECTOR, 4, [256, 128], [256, 128], Format::Rgba8)?;
        texture(ImageId::SCENE, 4, physical, logical, Format::Rgba8)?;
        for id in 9..=14 {
            let size = if id < 12 {
                physical
            } else {
                [304, (logical[1] * 304 / logical[0]).max(1)]
            };
            texture(ImageId(id), 4, size, logical, Format::Rgba8)?;
        }
        for divisor in [4, 8, 16] {
            let size = physical.map(|n| n.div_ceil(u32::from(divisor)));
            for id in [ImageId::FROST, ImageId::MODAL, ImageId::BLUR_SCRATCH] {
                texture(id, divisor, size, logical, Format::Rgba8)?;
            }
        }
        let mut output = |index: usize| -> Result<Binding, Error> {
            let bytes = u64::from(FRAME_BYTES);
            let physical = Region::new(outputs.start + index as u64 * bytes, bytes)
                .map_err(|_| Error::Invalid)?;
            let range = maps.add(Use::Output(index), physical)?;
            Binding::new(range, 0, descriptor(PANEL, Format::Bgra8), logical)
        };
        let outputs = [output(0)?, output(1)?, output(2)?];

        // A single low VA aperture uses one L0/L1/L2. Keep the table
        // allocation and one guard out of every leaf mapping.
        let l3_pages = maps.next_va.div_ceil(L3_SPAN) as usize;
        let tables = Region::new(available.start, (3 + l3_pages) as u64 * PAGE)
            .map_err(|_| Error::Capacity)?;
        let data_start = tables
            .start
            .checked_add(tables.size + PAGE)
            .ok_or(Error::Capacity)?;
        let owned = Region::new(available.start, tables.size + PAGE + maps.local_bytes)
            .map_err(|_| Error::Capacity)?;
        if !available.contains(owned) || owned.start + owned.size > 1 << 32 {
            return Err(Error::Capacity);
        }
        arena::validate_claim(
            owner,
            occupied.into_iter().chain([inherited]),
            owned.start,
            owned.size as usize,
        )
        .map_err(|_| Error::Invalid)?;
        for map in maps.entries[..maps.len].iter_mut().flatten() {
            if !matches!(map.purpose, Use::Output(_)) {
                map.physical.start += data_start;
            }
        }
        Ok(Self {
            owned,
            tables,
            l3_pages,
            maps,
            textures,
            outputs,
            arena,
            programs,
            demand,
        })
    }

    pub const fn owned(&self) -> Region {
        self.owned
    }
    pub const fn tables(&self) -> Region {
        self.tables
    }
    pub fn mappings(&self) -> impl Iterator<Item = Mapping> + '_ {
        self.maps.entries[..self.maps.len].iter().copied().flatten()
    }
    pub fn mapping(&self, purpose: Use) -> Option<Mapping> {
        self.mappings().find(|map| map.purpose == purpose)
    }
    pub(super) const fn demand(&self) -> Demand {
        self.demand
    }
    pub const fn arena(&self) -> &Arena {
        &self.arena
    }
    pub const fn programs(&self) -> &Library {
        &self.programs
    }
    pub fn bindings(&self, output: usize) -> Result<[Option<Binding>; TEXTURES], Error> {
        let mut textures = self.textures;
        textures[0] = Some(*self.outputs.get(output).ok_or(Error::Invalid)?);
        Ok(textures)
    }

    pub(super) fn bindings_at(
        &self,
        output: usize,
        epoch: u64,
    ) -> Result<[Option<Binding>; TEXTURES], Error> {
        let mut textures = self.bindings(output)?;
        for (key, binding) in textures.iter_mut().enumerate() {
            if let Some(binding) = binding
                && Use::Texture(key).contains_scene_data()
            {
                binding.surface.content = Content::Private { epoch };
            }
        }
        Ok(textures)
    }

    /// The BSP supplies exclusive NC/XN table access before AS activation.
    /// Each PTE is read back. Table staging doesn't open the AS or touch a
    /// texture, shader, scanout buffer or device register.
    pub fn stage_tables(&self, memory: &mut impl Memory) -> Result<StagedTables, arena::Error> {
        let words = self.tables.size as usize / 8;
        if memory.base() != self.tables.start || memory.words() != words {
            return Err(arena::Error::Bounds);
        }
        for index in 0..words {
            memory.write(index, self.table_word(index))?;
        }
        memory.publish();
        for index in 0..words {
            if memory.read(index)? != self.table_word(index) {
                return Err(arena::Error::Changed);
            }
        }
        Ok(StagedTables {
            root: self.tables.start as u32 | 7,
            commands: self.mapping(Use::Commands).ok_or(arena::Error::Bounds)?,
        })
    }

    fn table_word(&self, index: usize) -> u64 {
        let (table, within) = (index / TABLE_WORDS, index % TABLE_WORDS);
        let table_entry = |page| (self.tables.start + page * PAGE) | 3;
        match table {
            0 | 1 if within == 0 => table_entry(table as u64 + 1),
            2 if within < self.l3_pages => table_entry(3 + within as u64),
            3.. => {
                let va = (index - 3 * TABLE_WORDS) as u64 * PAGE;
                self.mappings()
                    .find(|map| va >= map.virtual_start && va < map.end())
                    .map_or(arena::INVALID, |map| {
                        (map.physical.start + va - map.virtual_start) | map.flags()
                    })
            }
            _ => arena::INVALID,
        }
    }
}

fn descriptor([width, height]: [u32; 2], format: Format) -> SurfaceDescriptor {
    SurfaceDescriptor {
        width,
        height,
        stride_bytes: (width as usize * format.bytes()).next_multiple_of(64),
        format,
        content: Content::Public,
    }
}

struct Maps {
    entries: [Option<Mapping>; MAX_MAPPINGS],
    len: usize,
    next_va: u64,
    local_bytes: u64,
}

impl Maps {
    const fn new() -> Self {
        Self {
            entries: [None; MAX_MAPPINGS],
            len: 0,
            next_va: 0x100000,
            local_bytes: 0,
        }
    }

    fn local(&mut self, purpose: Use, bytes: usize) -> Result<GpuRange, Error> {
        let bytes = (bytes as u64)
            .div_ceil(PAGE)
            .checked_mul(PAGE)
            .ok_or(Error::Capacity)?;
        let physical = Region::new(self.local_bytes, bytes).map_err(|_| Error::Capacity)?;
        let range = self.add(purpose, physical)?;
        self.local_bytes += bytes;
        Ok(range)
    }

    fn add(&mut self, purpose: Use, physical: Region) -> Result<GpuRange, Error> {
        let virtual_start = self.next_va;
        let range = GpuRange::new(virtual_start, physical.size as usize)?;
        self.next_va = range.end() + PAGE;
        if self.next_va > SCENE_ADDRESS_BYTES {
            return Err(Error::Capacity);
        }
        *self.entries.get_mut(self.len).ok_or(Error::Capacity)? = Some(Mapping {
            purpose,
            physical,
            virtual_start,
        });
        self.len += 1;
        Ok(range)
    }
}
