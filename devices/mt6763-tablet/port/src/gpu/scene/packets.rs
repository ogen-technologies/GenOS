//! Encodes a complete scene into caller-owned storage. The BSP retains the
//! backing mappings and publishes the packets only after successful staging.
use super::{Binding, Demand, Plan};
use crate::gpu::{
    bifrost::{
        ClearFramebuffer, ClearRequest, Coordinates, Filter, GPU_ID, GpuRange, LinearTexture,
        TextureRequest, geometry, raster, tiler, varyings, vertex,
    },
    cache::SCENE_ADDRESS_BYTES,
    programs::{Kind, Library},
};
use gen_graphics::{
    GraphicsError as Error, ImageId, batch::Step, instance::BYTES as INSTANCE_BYTES,
};
use gen_hal::viewport::Viewport;

const THREAD_STORAGE: usize = 256;
const RENDERERS: usize = 320;
const PREFIX: usize = RENDERERS + Kind::ALL.len() * 128;
const PASS_BYTES: usize = 576;
const DRAW_BYTES: usize = 1024;
const CORNERS_BYTES: usize = 64;

const PASS_FRAMEBUFFER: usize = 64;
const PASS_HEAP: usize = 256;
const PASS_TILER: usize = 320;
const PASS_VIEWPORT: usize = 512;
const PASS_SYSVALS: usize = 544;

const DRAW_TILER: usize = 192;
const DRAW_ATTRIBUTES: usize = 448;
const DRAW_ATTRIBUTE_BUFFERS: usize = 512;
const DRAW_VERTEX_VARYINGS: usize = 560;
const DRAW_FRAGMENT_VARYINGS: usize = 632;
const DRAW_VARYING_BUFFERS: usize = 704;
const DRAW_VERTEX_UBOS: usize = 752;
const DRAW_FRAGMENT_UBOS: usize = 768;
const DRAW_VERTEX_CONSTANTS: usize = 784;
const DRAW_FRAGMENT_CONSTANTS: usize = 816;
const DRAW_TEXTURES: usize = 832;
const DRAW_PLANES: usize = 896;
const DRAW_SAMPLERS: usize = 928;

/// Public laboratory intervention, never part of a production build. Keeps
/// the same jobs, geometry and memory owners. Scheduling and raster controls
/// are isolated comparisons, not production recovery paths.
#[cfg(feature = "lab-pixel-readback")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PublicChain {
    #[default]
    Baseline,
    Serial,
    Prefetch,
    SerialPrefetch,
    InvalidateTiler,
    LateFragments,
    InvalidateLateFragments,
}

#[cfg(feature = "lab-pixel-readback")]
impl PublicChain {
    fn headers(self, vertex: &mut u64, tiler: &mut u64, previous: u16) {
        if matches!(self, Self::Serial | Self::SerialPrefetch) {
            *vertex |= u64::from(previous) << 32;
        }
        if matches!(self, Self::Prefetch | Self::SerialPrefetch) {
            *vertex &= !0x800;
            *tiler &= !0x800;
        }
        if matches!(self, Self::InvalidateTiler | Self::InvalidateLateFragments) {
            *tiler |= 1 << 9; // v6 JOB_HEADER.invalidate_cache
        }
    }

    pub(crate) fn late_fragments(self) -> bool {
        matches!(self, Self::LateFragments | Self::InvalidateLateFragments)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pass {
    geometry: u32,
    fragment: u32,
    draws: u16,
}

impl Pass {
    pub const fn geometry_head(self) -> Option<u32> {
        if self.geometry == 0 {
            None
        } else {
            Some(self.geometry)
        }
    }
    pub const fn fragment_head(self) -> u32 {
        self.fragment
    }
    pub const fn draw_batches(self) -> u16 {
        self.draws
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    pub commands: usize,
    pub inputs: usize,
    pub varyings: usize,
    pub passes: usize,
}

impl Usage {
    pub(super) fn new(demand: Demand) -> Result<Self, Error> {
        let commands = demand
            .passes
            .checked_mul(PASS_BYTES)
            .and_then(|bytes| bytes.checked_add(PREFIX))
            .and_then(|bytes| bytes.checked_add(demand.draw_batches.checked_mul(DRAW_BYTES)?))
            .ok_or(Error::Capacity)?;
        Ok(Self {
            commands,
            inputs: CORNERS_BYTES
                .checked_add(demand.instance_bytes)
                .ok_or(Error::Capacity)?,
            varyings: demand.vertex_bytes,
            passes: demand.passes,
        })
    }
}

/// The checked GPU address ranges of an exclusive command/workspace owner.
/// Different ranges must have different backing pages, even when separately
/// mapped. The BSP establishes that invariant when creating the address space.
pub struct Arena {
    commands: GpuRange,
    inputs: GpuRange,
    varyings: GpuRange,
    heap: GpuRange,
    heap_bytes: usize,
    #[cfg(feature = "lab-pixel-readback")]
    public_chain: PublicChain,
}

pub struct Staging<'a> {
    pub commands: &'a mut [u64],
    pub inputs: &'a mut [u32],
    pub passes: &'a mut [Pass],
}

/// A fully encoded scene. Passes share the tiler heap and varying arena and
/// must execute in order, after both jobs and memory fences of the predecessor.
pub struct Encoded<'a> {
    passes: &'a [Pass],
    commands: &'a [u64],
    inputs: &'a [u32],
    epoch: u64,
    usage: Usage,
}

impl Encoded<'_> {
    pub fn passes(&self) -> &[Pass] {
        self.passes
    }
    pub fn commands(&self) -> &[u64] {
        self.commands
    }
    pub fn inputs(&self) -> &[u32] {
        self.inputs
    }
    pub const fn epoch(&self) -> u64 {
        self.epoch
    }
    pub const fn usage(&self) -> Usage {
        self.usage
    }
}

impl Arena {
    pub fn new(
        commands: GpuRange,
        inputs: GpuRange,
        varyings: GpuRange,
        heap: GpuRange,
        heap_bytes: usize,
    ) -> Result<Self, Error> {
        let ranges = [commands, inputs, varyings, heap];
        disjoint(&ranges)?;
        if ranges.iter().any(|range| range.end() > SCENE_ADDRESS_BYTES) {
            return Err(Error::Capacity);
        }
        if heap_bytes < crate::gpu::raster_image::HEAP_BYTES || !heap_bytes.is_multiple_of(4096) {
            return Err(Error::Capacity);
        }
        heap.address(0, heap_bytes, 4096)?;
        Ok(Self {
            commands,
            inputs,
            varyings,
            heap,
            heap_bytes,
            #[cfg(feature = "lab-pixel-readback")]
            public_chain: PublicChain::Baseline,
        })
    }

    #[cfg(feature = "lab-pixel-readback")]
    pub(crate) fn public_configuration(&self, public_chain: PublicChain) -> Self {
        Self {
            commands: self.commands,
            inputs: self.inputs,
            varyings: self.varyings,
            heap: self.heap,
            heap_bytes: self.heap_bytes,
            public_chain,
        }
    }

    pub fn encode<'a>(
        &self,
        plan: &Plan<'_>,
        library: &Library,
        staging: Staging<'a>,
    ) -> Result<Encoded<'a>, Error> {
        let usage = Usage::new(plan.demand())?;
        self.commands.address(0, usage.commands, 64)?;
        self.inputs.address(0, usage.inputs, 64)?;
        self.varyings.address(0, usage.varyings, 64)?;
        let writable = [self.commands, self.inputs, self.varyings, self.heap];
        if library.region().end() > SCENE_ADDRESS_BYTES
            || writable
                .iter()
                .any(|range| range.overlaps(library.region()))
            || plan.bindings().any(|binding| {
                let (pixels, _) = binding.region();
                pixels.end() > SCENE_ADDRESS_BYTES
                    || pixels.overlaps(library.region())
                    || writable.iter().any(|range| range.overlaps(pixels))
            })
        {
            return Err(Error::Invalid);
        }
        let commands = staging
            .commands
            .get_mut(..usage.commands / 8)
            .ok_or(Error::Capacity)?;
        let inputs = staging
            .inputs
            .get_mut(..usage.inputs / 4)
            .ok_or(Error::Capacity)?;
        let passes = staging
            .passes
            .get_mut(..usage.passes)
            .ok_or(Error::Capacity)?;
        let output = plan.binding(ImageId::OUTPUT)?;
        let [logical_width, logical_height] = output.logical();
        let viewport = Viewport::fit(
            output.surface().width as usize,
            output.surface().height as usize,
            logical_width as usize,
            logical_height as usize,
        )
        .ok_or(Error::Invalid)?;

        commands.fill(0);
        let mut encoder = Encoder {
            arena: self,
            viewport,
            commands,
            passes,
            pass: None,
            next_pass: 0,
            next_draw: PREFIX + PASS_BYTES * usage.passes,
            next_input: CORNERS_BYTES,
        };
        let result = plan
            .write_instances(&mut inputs[CORNERS_BYTES / 4..])
            .and_then(|_| {
                write_corners(inputs);
                encoder.encode(plan, library, usage)
            });
        if let Err(error) = result {
            encoder.commands.fill(0);
            inputs.fill(0);
            encoder.passes.fill(Pass::default());
            return Err(error);
        }
        Ok(Encoded {
            passes,
            commands,
            inputs,
            epoch: plan.epoch(),
            usage,
        })
    }
}

fn disjoint(ranges: &[GpuRange]) -> Result<(), Error> {
    for (index, range) in ranges.iter().enumerate() {
        if ranges[..index]
            .iter()
            .any(|previous| range.overlaps(*previous))
        {
            return Err(Error::Invalid);
        }
    }
    Ok(())
}

fn write_corners(inputs: &mut [u32]) {
    for (index, corner) in inputs[..CORNERS_BYTES / 4].chunks_exact_mut(4).enumerate() {
        corner.copy_from_slice(
            &[(index & 1) as u32, (index >> 1) as u32, 0, 1].map(|n| (n as f32).to_bits()),
        );
    }
}

fn floats(values: [f32; 4]) -> [u64; 2] {
    let [x, y, z, w] = values.map(|v| u64::from(v.to_bits()));
    [x | y << 32, z | w << 32]
}

fn ubo(address: u64, vec4s: u64) -> u64 {
    // The v6 pointer field drops the low four bits and starts at bit 12.
    (address << 8) | (vec4s - 1)
}

fn renderer_offset(program: Kind) -> usize {
    RENDERERS + program as usize * 128
}

struct OpenPass {
    index: usize,
    extent: [u32; 2],
    framebuffer: ClearFramebuffer,
    workspace: tiler::Workspace,
    varying_offset: usize,
    last_tiler_offset: Option<usize>,
    jobs: Pass,
}

impl OpenPass {
    fn offset(&self) -> usize {
        PREFIX + self.index * PASS_BYTES
    }
}

struct Encoder<'a> {
    arena: &'a Arena,
    viewport: Viewport,
    commands: &'a mut [u64],
    passes: &'a mut [Pass],
    pass: Option<OpenPass>,
    next_pass: usize,
    next_draw: usize,
    next_input: usize,
}

impl Encoder<'_> {
    fn write(&mut self, offset: usize, words: &[u64]) -> Result<(), Error> {
        self.arena.commands.address(offset, words.len() * 8, 8)?;
        let word = offset / 8;
        self.commands
            .get_mut(word..word + words.len())
            .ok_or(Error::Capacity)?
            .copy_from_slice(words);
        Ok(())
    }

    fn address(&self, offset: usize, bytes: usize, align: usize) -> Result<u64, Error> {
        self.arena.commands.address(offset, bytes, align)
    }

    fn encode(&mut self, plan: &Plan<'_>, library: &Library, usage: Usage) -> Result<(), Error> {
        self.write(0, &[0x00800080])?;
        self.write(128, &[0x00800080])?;
        // Local storage requires no TLS/WLS for these pinned system shaders.
        self.write(THREAD_STORAGE, &[0x1f << 32])?;
        for program in Kind::ALL {
            self.write(renderer_offset(program), library.state(program)?.words())?;
        }
        let logical = plan.binding(ImageId::OUTPUT)?.logical();
        let scale = self.viewport.width as f32 / logical[0] as f32;
        for step in plan.steps()? {
            match step {
                Step::Begin { target, clear } => self.begin(plan, target, clear)?,
                Step::Draw(draws) => {
                    let source = plan.binding(draws.source())?;
                    let extent = self.pass.as_ref().ok_or(Error::Invalid)?.extent;
                    let filter = if source.logical() == logical
                        && draws.pixel_aligned_layers(
                            logical,
                            [source.surface().width, source.surface().height],
                            extent,
                        ) {
                        Filter::Nearest
                    } else {
                        Filter::Linear
                    };
                    self.draw(
                        plan,
                        [draws.source(), draws.secondary_source()],
                        Kind::from_pipeline(draws.pipeline()),
                        draws.len(),
                        [scale, 0.0, 0.0, 0.0],
                        filter,
                    )?;
                }
                Step::Blur {
                    source,
                    target,
                    radius,
                    ..
                } => {
                    let scratch = ImageId::BLUR_SCRATCH;
                    let step = f32::from(radius) / 15.439746;
                    self.begin(plan, target, 0)?;
                    self.draw(
                        plan,
                        [source; 2],
                        Kind::Texture,
                        1,
                        [scale, 0.0, 0.0, 0.0],
                        Filter::Linear,
                    )?;
                    self.begin(plan, scratch, 0)?;
                    self.draw(
                        plan,
                        [target; 2],
                        Kind::Blur,
                        1,
                        [step / logical[0] as f32, 0.0, 0.0, 0.0],
                        Filter::Linear,
                    )?;
                    self.begin(plan, target, 0)?;
                    self.draw(
                        plan,
                        [scratch; 2],
                        Kind::Blur,
                        1,
                        [0.0, step / logical[1] as f32, 0.0, 0.0],
                        Filter::Linear,
                    )?;
                }
            }
        }
        self.finish_pass()?;
        if self.next_pass != usage.passes
            || self.next_draw != usage.commands
            || self.next_input != usage.inputs
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }

    fn begin(&mut self, plan: &Plan<'_>, target: ImageId, clear: u32) -> Result<(), Error> {
        self.finish_pass()?;
        let index = self.next_pass;
        let base = PREFIX + index * PASS_BYTES;
        let binding = plan.binding(target)?;
        let (pixels, pixel_offset) = binding.region();
        let surface = binding.surface();
        let rgba8 = u32::from_le_bytes([
            (clear >> 16) as u8,
            (clear >> 8) as u8,
            clear as u8,
            (clear >> 24) as u8,
        ]);
        let framebuffer = ClearFramebuffer::in_epoch(
            GPU_ID,
            pixels,
            self.arena.commands,
            ClearRequest {
                surface,
                pixel_offset,
                framebuffer_offset: base + PASS_FRAMEBUFFER,
                sample_offset: 0,
                rgba8,
            },
            plan.private_epoch(),
        )?;
        let workspace = tiler::Workspace::in_epoch(
            GPU_ID,
            tiler::TILER_FEATURES,
            self.arena.heap,
            self.arena.commands,
            tiler::WorkspaceRequest {
                width: surface.width,
                height: surface.height,
                content: plan.draw_content(),
                heap_offset: 0,
                heap_bytes: self.arena.heap_bytes,
                heap_descriptor_offset: base + PASS_HEAP,
                context_offset: base + PASS_TILER,
            },
            plan.private_epoch(),
        )?;
        let (x, y, width, height, direction) = if target == ImageId::OUTPUT {
            (
                self.viewport.left as f32,
                self.viewport.top as f32,
                self.viewport.width as f32,
                self.viewport.height as f32,
                -1.0,
            )
        } else {
            // A retained target is sampled by the shared v=1-y shader, just
            // like a cold uploaded image. Only panel rows face the other way.
            (0.0, 0.0, surface.width as f32, surface.height as f32, 1.0)
        };
        let (half_width, half_height) = (width * 0.5, height * 0.5);
        self.write(
            base + PASS_SYSVALS,
            &floats([half_width, direction * half_height, 0.5, 0.0]),
        )?;
        self.write(
            base + PASS_SYSVALS + 16,
            &floats([x + half_width, y + half_height, 0.5, 0.0]),
        )?;
        self.pass = Some(OpenPass {
            index,
            extent: [width as u32, height as u32],
            framebuffer,
            workspace,
            varying_offset: 0,
            last_tiler_offset: None,
            jobs: Pass {
                geometry: 0,
                fragment: self.address(base, 64, 64)? as u32,
                draws: 0,
            },
        });
        self.next_pass += 1;
        Ok(())
    }

    fn finish_pass(&mut self) -> Result<(), Error> {
        let Some(pass) = self.pass.take() else {
            return Ok(());
        };
        let base = pass.offset();
        let mut framebuffer = pass.framebuffer;
        if pass.jobs.draws != 0 {
            self.write(base + PASS_HEAP, pass.workspace.heap_words())?;
            self.write(base + PASS_TILER, pass.workspace.context_words())?;
            framebuffer = framebuffer.with_tiler(&pass.workspace)?;
        }
        self.write(base + PASS_FRAMEBUFFER, framebuffer.words())?;
        self.write(base + 16, &[0x1_0813])?; // Fragment, index 1, no prefetch
        self.write(base + 32, framebuffer.fragment_payload())?;
        *self.passes.get_mut(pass.index).ok_or(Error::Capacity)? = pass.jobs;
        Ok(())
    }

    fn draw(
        &mut self,
        plan: &Plan<'_>,
        images: [ImageId; 2],
        program: Kind,
        count: usize,
        fragment_constants: [f32; 4],
        filter: Filter,
    ) -> Result<(), Error> {
        let mut pass = self.pass.take().ok_or(Error::Invalid)?;
        let base = self.next_draw;
        let input_offset = self.next_input.next_multiple_of(64);
        let position_bytes = count * 4 * varyings::POSITION_STRIDE;
        let varying_bytes = count * 4 * varyings::VARYING_STRIDE;
        let source = plan.binding(images[0])?;
        let content = plan.draw_content();
        let commands = self.arena.commands;
        let inputs = geometry::QuadInputs::in_epoch(
            GPU_ID,
            self.arena.inputs,
            commands,
            geometry::QuadRequest {
                count,
                content,
                corners_offset: 0,
                instances_offset: input_offset,
                attributes_offset: base + DRAW_ATTRIBUTES,
                buffers_offset: base + DRAW_ATTRIBUTE_BUFFERS,
            },
            plan.private_epoch(),
        )?;
        let outputs = varyings::QuadOutputs::in_epoch(
            GPU_ID,
            self.arena.varyings,
            commands,
            varyings::QuadRequest {
                count,
                content,
                positions_offset: pass.varying_offset,
                varyings_offset: pass.varying_offset + position_bytes,
                vertex_attributes_offset: base + DRAW_VERTEX_VARYINGS,
                fragment_attributes_offset: base + DRAW_FRAGMENT_VARYINGS,
                buffers_offset: base + DRAW_VARYING_BUFFERS,
            },
            plan.private_epoch(),
        )?;
        let vertex_index = pass.jobs.draws * 2 + 1;
        let vertex = vertex::Job::new(
            GPU_ID,
            commands,
            &inputs,
            &outputs,
            vertex::Request {
                job_offset: base,
                renderer_offset: renderer_offset(Kind::Vertex),
                uniform_offset: base + DRAW_VERTEX_UBOS,
                thread_storage_offset: THREAD_STORAGE,
                job_index: vertex_index,
            },
        )?;
        let tiler = raster::QuadJob::for_program(
            GPU_ID,
            commands,
            &inputs,
            &outputs,
            &pass.workspace,
            raster::QuadRequest {
                job_offset: base + DRAW_TILER,
                viewport_offset: pass.offset() + PASS_VIEWPORT,
                renderer_offset: renderer_offset(program),
                uniform_offset: base + DRAW_FRAGMENT_UBOS,
                texture_offset: base + DRAW_TEXTURES,
                sampler_offset: base + DRAW_SAMPLERS,
                thread_storage_offset: THREAD_STORAGE,
                job_index: vertex_index + 1,
            },
            program,
        )?;
        let vertex_header = vertex.words()[2];
        // The two existing painter-order edges are mandatory in every mode.
        let tiler_header = tiler.words()[2]
            | (u64::from(vertex_index) << 32)
            | (u64::from(vertex_index - 1) << 48);
        #[cfg(feature = "lab-pixel-readback")]
        let (vertex_header, tiler_header) = {
            let (mut v, mut t) = (vertex_header, tiler_header);
            self.arena
                .public_chain
                .headers(&mut v, &mut t, vertex_index - 1);
            (v, t)
        };
        self.write(base, vertex.words())?;
        self.write(base + 16, &[vertex_header])?;
        self.write(base + DRAW_TILER, tiler.words())?;
        // Vertex jobs may run independently. Each tiler waits for its own
        // vertex and the previous tiler, so painter order survives batching.
        self.write(base + 24, &[tiler.address()])?;
        self.write(base + DRAW_TILER + 16, &[tiler_header])?;
        if let Some(last) = pass.last_tiler_offset {
            self.write(last + 24, &[vertex.address()])?;
        } else {
            pass.jobs.geometry = vertex.address() as u32;
            self.write(pass.offset() + PASS_VIEWPORT, tiler.viewport_words())?;
        }
        self.write(base + DRAW_ATTRIBUTES, inputs.attributes())?;
        self.write(base + DRAW_ATTRIBUTE_BUFFERS, inputs.buffers())?;
        self.write(base + DRAW_VERTEX_VARYINGS, outputs.vertex_attributes())?;
        self.write(base + DRAW_FRAGMENT_VARYINGS, outputs.fragment_attributes())?;
        self.write(base + DRAW_VARYING_BUFFERS, outputs.buffers())?;

        let logical = plan.binding(ImageId::OUTPUT)?.logical();
        let source_size = source.logical();
        let surface = source.surface();
        self.write(
            base + DRAW_VERTEX_CONSTANTS,
            &floats([2.0 / logical[0] as f32, -2.0 / logical[1] as f32, 0.0, 0.0]),
        )?;
        self.write(
            base + DRAW_VERTEX_CONSTANTS + 16,
            &floats([
                1.0 / source_size[0] as f32,
                1.0 / source_size[1] as f32,
                1.0 / surface.width as f32,
                1.0 / surface.height as f32,
            ]),
        )?;
        self.write(
            base + DRAW_VERTEX_UBOS,
            &[
                ubo(self.address(base + DRAW_VERTEX_CONSTANTS, 32, 16)?, 2),
                ubo(self.address(pass.offset() + PASS_SYSVALS, 32, 16)?, 2),
            ],
        )?;
        if program.uniforms() != 0 {
            self.write(base + DRAW_FRAGMENT_CONSTANTS, &floats(fragment_constants))?;
            self.write(
                base + DRAW_FRAGMENT_UBOS,
                &[ubo(
                    self.address(base + DRAW_FRAGMENT_CONSTANTS, 16, 16)?,
                    1,
                )],
            )?;
        }
        self.texture(base, 0, source, filter, plan.private_epoch())?;
        if program.textures() == 2 {
            self.texture(
                base,
                1,
                plan.binding(images[1])?,
                Filter::Linear,
                plan.private_epoch(),
            )?;
        }
        pass.last_tiler_offset = Some(base + DRAW_TILER);
        pass.jobs.draws += 1;
        pass.varying_offset += position_bytes + varying_bytes;
        self.pass = Some(pass);
        self.next_draw += DRAW_BYTES;
        self.next_input = input_offset + count * INSTANCE_BYTES;
        Ok(())
    }

    fn texture(
        &mut self,
        base: usize,
        slot: usize,
        source: Binding,
        filter: Filter,
        epoch: Option<u64>,
    ) -> Result<(), Error> {
        let (pixels, pixel_offset) = source.region();
        let request = TextureRequest {
            surface: source.surface(),
            pixel_offset,
            descriptor_offset: base + DRAW_TEXTURES + slot * 32,
            plane_offset: base + DRAW_PLANES + slot * 16,
            sampler_offset: base + DRAW_SAMPLERS + slot * 32,
            filter,
            coordinates: Coordinates::Normalized,
        };
        let texture = LinearTexture::in_epoch(GPU_ID, pixels, self.arena.commands, request, epoch)?;
        self.write(request.descriptor_offset, texture.texture_words())?;
        self.write(request.plane_offset, texture.plane_words())?;
        self.write(request.sampler_offset, texture.sampler_words())
    }
}
