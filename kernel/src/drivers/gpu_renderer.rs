//! Rust compositor backend for VirGL. Fixed arenas, batched instanced quads,
//! native rasterization, cached textures, and bounded asynchronous submissions.
use super::virtio_gpu::{CONTEXT, Ticket, Transport};
use crate::arch::aarch64::timer;
use gen_graphics::{
    Command, Draw, FrameToken, GraphicsCapabilities, GraphicsError as Error, ImageId, ImagePixels,
    ImageUpload, Primitive, Rect, SceneFrame,
    batch::{Batches, Step},
    instance::{Instance, WORDS as INSTANCE_WORDS},
    virgl::{Encoder, Payload},
    virtio::Request,
};
use gen_graphics::{
    device::{Presenter, RenderDevice},
    resources::{Budget, Content, Format, SurfaceDescriptor},
    submission::{FrameEvent, FrameLease, ScanoutEvent},
};
use gen_hal::viewport::Viewport;

const WIRE_WORDS: usize = 320 * 1024;
const BATCH: usize = 256;
const MAX_PACKETS: usize = 12;
const PACKET_WORDS: usize = 60000;
const VERTEX: u32 = 3000;
const INSTANCES: u32 = 3001;
const INSTANCE_BYTES: usize = (gen_graphics::MAX_COMMANDS + 64) * INSTANCE_WORDS * 4;
struct UploadCursor {
    resource: u32,
    offset: u32,
}
const MAIN_SHADER: u32 = 11;
const BLUR_SHADER: u32 = 12;
const GLASS_SHADER: u32 = 13;
const TEXTURE_SHADER: u32 = 14;
const BACKDROP_SHADER: u32 = 15;
const STRAIGHT_BLEND: u32 = 1;
const LAYER_BLEND: u32 = 17;
const OPAQUE_BLEND: u32 = 18;
const LAYER_SHADER: u32 = 19;
const MAX_TEXTURES: usize = 48;
const PRIVATE_TEXTURES: [usize; 22] = [
    3, 6, 7, 9, 10, 11, 12, 13, 14, 15, 19, 23, 35, 39, 40, 41, 42, 43, 44, 45, 46, 47,
];
static mut WIRE: [u32; WIRE_WORDS] = [0; WIRE_WORDS];

/// Fragment output representation and blend factors are one state. In
/// particular, a retained layer must never inherit straight-alpha blending.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PipelineState {
    shader: u32,
    blend: u32,
}
impl PipelineState {
    const GEOMETRY: Self = Self {
        shader: MAIN_SHADER,
        blend: STRAIGHT_BLEND,
    };
    fn for_pipeline(pipeline: gen_graphics::instance::Pipeline) -> Self {
        use gen_graphics::instance::Pipeline;
        let (shader, blend) = match pipeline {
            Pipeline::Geometry => (MAIN_SHADER, STRAIGHT_BLEND),
            Pipeline::Texture => (TEXTURE_SHADER, STRAIGHT_BLEND),
            Pipeline::Layer => (LAYER_SHADER, LAYER_BLEND),
            Pipeline::Glass => (GLASS_SHADER, STRAIGHT_BLEND),
            // Backdrop's validated contract guarantees opaque full coverage.
            Pipeline::Backdrop => (BACKDROP_SHADER, OPAQUE_BLEND),
        };
        Self { shader, blend }
    }
    fn bind(self, e: &mut Encoder<'_>, previous: Option<Self>) -> Result<(), Error> {
        if previous.is_none_or(|state| state.shader != self.shader) {
            e.command(31, 0, &[self.shader, 1])?;
        }
        if previous.is_none_or(|state| state.blend != self.blend) {
            e.command(2, 1, &[self.blend])?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Texture {
    resource: u32,
    width: u32,
    height: u32,
    logical_width: u32,
    logical_height: u32,
    format: u32,
    // Projection, then logical/atlas reciprocals, computed at allocation/upload.
    // The vertex shader chooses the atlas pair for glyphs, logical otherwise.
    vertex_constants: [u32; 8],
}
impl Texture {
    fn set_mapping(&mut self, width: u32, height: u32) {
        self.logical_width = width;
        self.logical_height = height;
        self.vertex_constants[4..].copy_from_slice(&[
            f(1. / width as f32),
            f(1. / height as f32),
            f(1. / self.width as f32),
            f(1. / self.height as f32),
        ]);
    }
    fn surface(self) -> u32 {
        self.resource + 10000
    }
    fn sampler(self) -> u32 {
        self.resource + 20000
    }
}
#[derive(Clone, Copy)]
struct InFlight {
    token: FrameToken,
    tickets: [Option<Ticket>; MAX_PACKETS],
    fence: Ticket,
    since: u64,
}
pub struct VirglDevice {
    transport: Transport,
    wire: &'static mut [u32],
    textures: [Option<Texture>; MAX_TEXTURES],
    outputs: [Texture; 3],
    flights: [Option<InFlight>; 2],
    epoch: u64,
    front: Option<usize>,
    budget: Budget,
    blank: Option<(Ticket, u64)>,
    divisor: u8,
    clear_private: bool,
    viewport: Viewport,
    font: gen_graphics::GlyphMap,
    logical: (u32, u32),
    dma: usize,
    cost: gen_graphics::SubmissionCost,
}
fn f(value: f32) -> u32 {
    value.to_bits()
}
fn projection(logical: (u32, u32)) -> [u32; 8] {
    [
        f(2. / logical.0 as f32),
        f(-2. / logical.1 as f32),
        0,
        0,
        0,
        0,
        0,
        0,
    ]
}
fn shader(e: &mut Encoder<'_>, handle: u32, stage: u32, source: &str) -> Result<(), Error> {
    use gen_graphics::shader::{ABI, Program, Stage, Target};
    Program {
        abi: ABI,
        target: Target::VirglTgsi,
        stage: match stage {
            0 => Stage::Vertex,
            1 => Stage::Fragment,
            _ => return Err(Error::Invalid),
        },
        code: source.as_bytes(),
        entry: 0,
        scratch_bytes: 0,
    }
    .validate(Target::VirglTgsi)?;
    let mut text = [0u32; 4096];
    if source.len() + 1 > text.len() * 4 {
        return Err(Error::Capacity);
    }
    for (i, byte) in source.bytes().enumerate() {
        text[i / 4] |= u32::from(byte) << ((i % 4) * 8);
    }
    e.command_parts(
        1,
        4,
        &[handle, stage, (source.len() + 1) as u32, 8192, 0],
        &text[..(source.len() + 1).div_ceil(4)],
    )
}
fn texture_objects(
    transport: &mut Transport,
    texture: Texture,
    renderable: bool,
) -> Result<(), Error> {
    let mut words = [0; 32];
    let mut e = Encoder::new(&mut words);
    e.command(
        1,
        6,
        &[
            texture.sampler(),
            texture.resource,
            texture.format | (2 << 24),
            0,
            0,
            0x688,
        ],
    )?;
    if renderable {
        e.command(
            1,
            8,
            &[texture.surface(), texture.resource, texture.format, 0, 0],
        )?;
    }
    transport.execute(e.words())
}
impl VirglDevice {
    fn erase_private_before_upload(&mut self) -> Result<(), Error> {
        if !self.clear_private {
            return Ok(());
        }
        if self.blank.is_some() || self.flights.iter().any(Option::is_some) {
            return Err(Error::Busy);
        }
        let mut e = Encoder::new(self.wire);
        for output in self.outputs {
            Self::begin(&mut e, output, None, 0)?;
        }
        for key in PRIVATE_TEXTURES {
            if let Some(texture) = self.textures[key] {
                Self::begin(&mut e, texture, None, 0)?;
            }
        }
        self.transport.execute(e.words())?;
        self.clear_private = false;
        Ok(())
    }
    /// # Safety
    /// One instance, after board MMU setup. Owns GPU DMA and the WIRE arena.
    pub unsafe fn init(
        config: super::virtio_gpu::Configuration,
        physical: (usize, usize),
        logical: (usize, usize),
    ) -> Result<Self, Error> {
        let mut transport = unsafe { Transport::init(config)? };
        transport.context()?;
        let viewport =
            Viewport::fit(physical.0, physical.1, logical.0, logical.1).ok_or(Error::Invalid)?;
        let max = transport.max_texture_size as usize;
        if physical.0 > max || physical.1 > max {
            return Err(Error::Unsupported);
        }
        // Seven full-size RGBA targets plus three blur targets at each of
        // 1/4, 1/8 and 1/16 need about 29 bytes per physical pixel. Reserve
        // 20 MiB for atlases, instance buffers, rounding and three logical-size
        // departing cards. Live cards reuse full-resolution launcher targets;
        // this bound still admits every supported display up to 8 Mpixels.
        // Each allocation below also checks the actual cumulative byte count.
        let estimate = physical
            .0
            .checked_mul(physical.1)
            .and_then(|n| n.checked_mul(29))
            .and_then(|n| n.checked_add(20 * 1024 * 1024))
            .ok_or(Error::Capacity)?;
        if estimate > gen_graphics::MAX_GPU_BYTES {
            return Err(Error::Capacity);
        }
        let mut outputs = [Texture {
            resource: 0,
            width: physical.0 as u32,
            height: physical.1 as u32,
            logical_width: logical.0 as u32,
            logical_height: logical.1 as u32,
            format: 1,
            vertex_constants: projection((logical.0 as u32, logical.1 as u32)),
        }; 3];
        let mut allocated = 0;
        for (i, output) in outputs.iter_mut().enumerate() {
            output.resource = 2000 + i as u32;
            output.set_mapping(logical.0 as u32, logical.1 as u32);
            transport.resource(
                output.resource,
                2,
                1,
                2 | 8 | (1 << 18),
                output.width,
                output.height,
            )?;
            texture_objects(&mut transport, *output, true)?;
            allocated += output.width as usize * output.height as usize * 4;
        }
        transport.resource(VERTEX, 0, 64, 16, 6 * 16, 1)?;
        for i in 0..3 {
            transport.resource(INSTANCES + i, 0, 64, 16, INSTANCE_BYTES as u32, 1)?;
        }
        allocated += INSTANCE_BYTES * 3 + 6 * 16;
        let wire =
            unsafe { core::slice::from_raw_parts_mut((&raw mut WIRE).cast::<u32>(), WIRE_WORDS) };
        let mut renderer = Self {
            transport,
            wire,
            textures: [None; MAX_TEXTURES],
            outputs,
            flights: [None; 2],
            cost: Default::default(),
            epoch: 0,
            front: None,
            budget: {
                let mut budget = Budget::new(gen_graphics::MAX_GPU_BYTES)?;
                budget.reserve(allocated)?;
                budget
            },
            blank: None,
            divisor: 4,
            clear_private: false,
            font: Default::default(),
            logical: (logical.0 as u32, logical.1 as u32),
            dma: config.dma,
            viewport,
        };
        renderer.initialize_pipeline()?;
        renderer.allocate(
            6,
            renderer.viewport.width as u32,
            renderer.viewport.height as u32,
            1,
            true,
        )?;
        for id in 9..12 {
            renderer.allocate(
                id,
                renderer.viewport.width as u32,
                renderer.viewport.height as u32,
                1,
                true,
            )?;
        }
        // Extra recent-window surfaces are only card-sized. The first three
        // reuse launcher layers 9..11; no full-screen texture per background app.
        for id in 12..15 {
            renderer.allocate(
                id,
                304,
                (logical.1 as u32 * 304) / logical.0 as u32,
                1,
                true,
            )?;
        }
        for (level, divisor) in [4, 8, 16].into_iter().enumerate() {
            for id in [2, 3, 7] {
                renderer.allocate(
                    id + level * 16,
                    (renderer.viewport.width as u32).div_ceil(divisor),
                    (renderer.viewport.height as u32).div_ceil(divisor),
                    1,
                    true,
                )?;
            }
        }
        renderer.upload(ImageUpload {
            id: ImageId(8),
            width: 1,
            height: 1,
            logical_width: 1,
            logical_height: 1,
            pixels: ImagePixels::Rgba(&[255; 4]),
            glyphs: None,
        })?;
        Ok(renderer)
    }
    pub fn enable_interrupts<C: gen_hal::InterruptController>(&mut self) -> Result<(), Error> {
        self.transport.enable_interrupts::<C>()
    }
    fn allocate(
        &mut self,
        key: usize,
        width: u32,
        height: u32,
        format: u32,
        renderable: bool,
    ) -> Result<Texture, Error> {
        if key >= MAX_TEXTURES
            || width == 0
            || height == 0
            || width > self.transport.max_texture_size
            || height > self.transport.max_texture_size
            || self.textures[key].is_some()
        {
            return Err(Error::Invalid);
        }
        let pixel_format = if format == 64 {
            Format::Alpha8
        } else {
            Format::Rgba8
        };
        let bytes = SurfaceDescriptor {
            width,
            height,
            stride_bytes: (width as usize)
                .checked_mul(pixel_format.bytes())
                .ok_or(Error::Capacity)?,
            format: pixel_format,
            content: Content::Private { epoch: self.epoch },
        }
        .bytes(self.transport.max_texture_size)?;
        let mut budget = self.budget;
        budget.reserve(bytes)?;
        let mut texture = Texture {
            resource: 1000 + key as u32,
            width,
            height,
            logical_width: self.logical.0,
            logical_height: self.logical.1,
            format,
            vertex_constants: projection(self.logical),
        };
        texture.set_mapping(self.logical.0, self.logical.1);
        self.transport.resource(
            texture.resource,
            2,
            format,
            8 | if renderable { 2 } else { 0 },
            width,
            height,
        )?;
        texture_objects(&mut self.transport, texture, renderable)?;
        self.budget = budget;
        self.textures[key] = Some(texture);
        Ok(texture)
    }
    fn initialize_pipeline(&mut self) -> Result<(), Error> {
        let mut e = Encoder::new(self.wire);
        shader(&mut e, 10, 0, include_str!("shaders/ui.vert.tgsi"))?;
        shader(&mut e, MAIN_SHADER, 1, include_str!("shaders/ui.frag.tgsi"))?;
        shader(
            &mut e,
            TEXTURE_SHADER,
            1,
            include_str!("shaders/texture.frag.tgsi"),
        )?;
        shader(
            &mut e,
            LAYER_SHADER,
            1,
            include_str!("shaders/layer.frag.tgsi"),
        )?;
        shader(
            &mut e,
            BACKDROP_SHADER,
            1,
            include_str!("shaders/backdrop.frag.tgsi"),
        )?;
        shader(
            &mut e,
            GLASS_SHADER,
            1,
            include_str!("shaders/glass.frag.tgsi"),
        )?;
        shader(
            &mut e,
            BLUR_SHADER,
            1,
            include_str!("shaders/blur.frag.tgsi"),
        )?;
        // Straight alpha, preserving destination coverage. No depth or culling.
        let source_over = 1 | (19 << 9) | (1 << 17) | (19 << 22) | (15 << 27);
        for (handle, state) in [
            (STRAIGHT_BLEND, source_over | (3 << 4)),
            (LAYER_BLEND, source_over | (1 << 4)),
            (OPAQUE_BLEND, 15 << 27),
        ] {
            e.command(1, 1, &[handle, 0, 0, state, 0, 0, 0, 0, 0, 0, 0])?;
        }
        e.command(2, 1, &[STRAIGHT_BLEND])?;
        e.command(1, 2, &[2, 1 << 29, f(1.0), 0, 0, f(1.0), 0, 0, 0])?;
        e.command(2, 2, &[2])?;
        e.command(1, 3, &[3, 0, 0, 0, 0])?;
        e.command(2, 3, &[3])?;
        let mut elements = [0; 33];
        elements[0] = 4;
        for i in 0..8 {
            elements[1 + i * 4] = if i == 0 {
                0
            } else {
                gen_graphics::instance::ATTRIBUTES[i - 1].offset
            };
            elements[2 + i * 4] = u32::from(i != 0);
            elements[3 + i * 4] = u32::from(i != 0);
            // VirGL stable format IDs: float quad; RGBA8 UNORM colours;
            // signed 32-bit geometry/parameters, converted by I2F in the VS.
            elements[4 + i * 4] = if i == 0 {
                31
            } else {
                match gen_graphics::instance::ATTRIBUTES[i - 1].format {
                    gen_graphics::instance::Format::Unorm8x4 => 67,
                    gen_graphics::instance::Format::Signed32x4 => 200,
                }
            };
        }
        e.command(1, 5, &elements)?;
        e.command(2, 5, &[4])?;
        e.command(31, 0, &[10, 0])?;
        e.command(31, 0, &[MAIN_SHADER, 1])?;
        e.command(
            1,
            7,
            &[
                16,
                2 | (2 << 3) | (2 << 6) | (1 << 9) | (2 << 11) | (1 << 13),
                0,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        e.command(18, 0, &[1, 0, 16, 16])?;
        e.command(24, 0, &[u32::MAX])?;
        let vertices: [f32; 24] = [
            0., 0., 0., 1., 1., 0., 0., 1., 0., 1., 0., 1., 0., 1., 0., 1., 1., 0., 0., 1., 1., 1.,
            0., 1.,
        ];
        let vertices = vertices.map(f);
        e.command_parts(9, 0, &[VERTEX, 0, 2, 0, 0, 0, 0, 0, 96, 1, 1], &vertices)?;
        e.command(
            6,
            0,
            &[16, 0, VERTEX, (INSTANCE_WORDS * 4) as u32, 0, INSTANCES],
        )?;
        e.command(
            12,
            0,
            &[
                0,
                0,
                f(2.0 / self.logical.0 as f32),
                f(-2.0 / self.logical.1 as f32),
                0,
                0,
            ],
        )?;
        e.command(
            12,
            0,
            &[
                1,
                0,
                f(self.viewport.width as f32 / self.logical.0 as f32),
                0,
                0,
                0,
            ],
        )?;
        self.transport.execute(e.words())
    }
    fn begin(
        e: &mut Encoder<'_>,
        texture: Texture,
        viewport: Option<&Viewport>,
        clear: u32,
    ) -> Result<(), Error> {
        e.command(5, 0, &[1, 0, texture.surface()])?;
        let (x, y, w, h) = viewport.map_or((0, 0, texture.width, texture.height), |v| {
            (v.left as u32, v.top as u32, v.width as u32, v.height as u32)
        });
        e.command(
            4,
            0,
            &[
                0,
                f(w as f32 / 2.),
                f(h as f32 / 2.),
                f(0.5),
                f(x as f32 + w as f32 / 2.),
                f(y as f32 + h as f32 / 2.),
                f(0.5),
            ],
        )?;
        e.command(
            7,
            0,
            &[
                4,
                f(((clear >> 16) & 255) as f32 / 255.),
                f(((clear >> 8) & 255) as f32 / 255.),
                f((clear & 255) as f32 / 255.),
                f(((clear >> 24) & 255) as f32 / 255.),
                0,
                0,
                0,
            ],
        )
    }
    fn instances(
        e: &mut Encoder<'_>,
        count: usize,
        texture: Texture,
        backdrop: Texture,
        upload: &mut UploadCursor,
        encode: impl FnOnce(&mut Payload<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if count == 0 {
            return Ok(());
        }
        if count > BATCH {
            return Err(Error::Capacity);
        }
        let bytes = (count * INSTANCE_WORDS * 4) as u32;
        let end = upload.offset.checked_add(bytes).ok_or(Error::Capacity)?;
        if end as usize > INSTANCE_BYTES {
            return Err(Error::Capacity);
        }
        // VirGL INLINE_WRITE is explicitly unsynchronized. Each batch owns a
        // fresh range and each in-flight frame owns a separate buffer.
        e.command_generated(
            9,
            0,
            &[
                upload.resource,
                0,
                2,
                0,
                0,
                upload.offset,
                0,
                0,
                bytes,
                1,
                1,
            ],
            count * INSTANCE_WORDS,
            encode,
        )?;
        e.command(
            6,
            0,
            &[
                16,
                0,
                VERTEX,
                (INSTANCE_WORDS * 4) as u32,
                upload.offset,
                upload.resource,
            ],
        )?;
        upload.offset = end;
        // Both fixed samplers clamp to the edge, including the refracted and
        // reflected glass coordinates. The shader never needs a writable input.
        // Inline constants replace buffer zero; preserve projection alongside
        // the sampling scale (two vec4s), rather than creating another binding.
        e.command_parts(12, 0, &[0, 0], &texture.vertex_constants)?;
        e.command(10, 0, &[1, 0, texture.sampler(), backdrop.sampler()])?;
        e.command(8, 0, &[0, 6, 4, 0, count as u32, 0, 0, 0, 0, 0, 5, 0])
    }
    #[allow(clippy::too_many_arguments)] // Downsample and two passes share one checked upload cursor.
    fn blur(
        e: &mut Encoder<'_>,
        source: Texture,
        scratch: Texture,
        target: Texture,
        radius: u8,
        scale: f32,
        font: &gen_graphics::GlyphMap,
        upload: &mut UploadCursor,
    ) -> Result<(), Error> {
        let bounds = Rect::new(
            0,
            0,
            source.logical_width as i32,
            source.logical_height as i32,
        );
        let draw = Draw {
            primitive: Primitive::Image,
            bounds,
            clip: bounds,
            source: bounds,
            alpha: 255,
            ..Draw::default()
        };
        let instance = Instance::new(draw, font)?;
        // Filter a reduced image, never widely separated samples of sharp text.
        // Reuse the existing target as the downsample; no extra texture is needed.
        e.command(2, 1, &[STRAIGHT_BLEND])?;
        e.command(31, 0, &[TEXTURE_SHADER, 1])?;
        Self::begin(e, target, None, 0)?;
        Self::instances(e, 1, source, source, upload, |out| {
            out.extend(instance.words())
        })?;
        e.command(31, 0, &[BLUR_SHADER, 1])?;
        // 33 Gaussian taps (sigma 8), paired into 17 bilinear fetches. The
        // support is continuous at phone densities; radius remains logical for
        // both the low-resolution wallpaper and native-resolution scene.
        let step = f32::from(radius) / 15.439746;
        for (src, dst, horizontal) in [(target, scratch, true), (scratch, target, false)] {
            Self::begin(e, dst, None, 0)?;
            e.command(
                12,
                0,
                &[
                    1,
                    0,
                    f(if horizontal {
                        step / source.logical_width as f32
                    } else {
                        0.
                    }),
                    f(if horizontal {
                        0.
                    } else {
                        step / source.logical_height as f32
                    }),
                    0,
                    0,
                ],
            )?;
            Self::instances(e, 1, src, src, upload, |out| out.extend(instance.words()))?;
        }
        e.command(31, 0, &[MAIN_SHADER, 1])?;
        e.command(12, 0, &[1, 0, f(scale), 0, 0, 0])
    }
    pub fn capture(&mut self, out: &mut [u32]) -> Result<(), Error> {
        // Explicit developer capture only. Never performed on the animation path.
        let front = self.front.ok_or(Error::Busy)?;
        let texture = self.outputs[front];
        if out.len() != texture.width as usize * texture.height as usize {
            return Err(Error::Invalid);
        }
        let staging = self.dma + 9 * 1024 * 1024;
        let rows = (1024 * 1024 / (texture.width as usize * 4)).max(1);
        self.transport.control(
            0x106,
            0,
            &[
                texture.resource,
                1,
                staging as u32,
                0,
                (rows * texture.width as usize * 4) as u32,
                0,
            ],
        )?;
        for y in (0..texture.height as usize).step_by(rows) {
            let height = rows.min(texture.height as usize - y);
            let ticket = self.transport.submit(
                0x206,
                CONTEXT,
                true,
                &[
                    0,
                    y as u32,
                    0,
                    texture.width,
                    height as u32,
                    1,
                    0,
                    0,
                    texture.resource,
                    0,
                    texture.width * 4,
                    texture.width * 4 * height as u32,
                ],
                &[],
            )?;
            self.transport.wait(ticket)?;
            self.transport.release(ticket)?;
            unsafe {
                core::ptr::copy_nonoverlapping(
                    staging as *const u32,
                    out.as_mut_ptr().add(y * texture.width as usize),
                    height * texture.width as usize,
                );
            }
        }
        self.transport.control(0x107, 0, &[texture.resource, 0])
    }
}
impl RenderDevice for VirglDevice {
    type Prepared = Prepared;
    fn cpu_composition_supported(&self) -> bool {
        self.textures[usize::from(ImageId::SCENE.0)]
            .is_some_and(|t| (t.width, t.height) == self.logical)
    }
    fn prepare_cpu(
        &mut self,
        frame: gen_graphics::CpuFrame<'_>,
        lease: FrameLease,
    ) -> Result<Prepared, Error> {
        frame.validate()?;
        if !self.cpu_composition_supported() {
            return Err(Error::Unsupported);
        }
        if (frame.width, frame.height) != self.logical
            || frame.epoch != self.epoch
            || lease.token.epoch != frame.epoch
        {
            return Err(Error::Invalid);
        }
        self.transport.poll()?;
        self.poll_blank()?;
        if self.blank.is_some() || self.flights.iter().any(Option::is_some) {
            return Err(Error::Busy);
        }
        // A pending security erasure must precede the new private upload. It
        // cannot be deferred into prepare(), where it would erase this frame.
        self.erase_private_before_upload()?;
        self.upload(ImageUpload {
            id: ImageId::SCENE,
            width: frame.width,
            height: frame.height,
            logical_width: frame.width,
            logical_height: frame.height,
            pixels: ImagePixels::Xrgb(frame.pixels),
            glyphs: None,
        })?;
        let bounds = Rect::new(0, 0, frame.width as i32, frame.height as i32);
        let mut commands = [Command::EMPTY; 2];
        let mut scene = SceneFrame::new(&mut commands, frame.epoch);
        scene.push(Command::Begin {
            target: ImageId::OUTPUT,
            clear: 0,
        });
        scene.push(Command::Draw(Draw {
            primitive: Primitive::Image,
            bounds,
            clip: bounds,
            image: ImageId::SCENE,
            source: bounds,
            alpha: 255,
            ..Draw::default()
        }));
        self.prepare(&scene, lease)
    }
    fn submission_cost(&self) -> gen_graphics::SubmissionCost {
        self.cost
    }
    fn stop(&mut self) -> Result<(), Error> {
        self.transport.stop()?;
        self.wire.fill(0);
        self.flights = [None; 2];
        self.blank = None;
        Ok(())
    }
    fn capabilities(&self) -> GraphicsCapabilities {
        GraphicsCapabilities {
            backend: "virgl",
            accelerated: true,
            width: self.outputs[0].width,
            height: self.outputs[0].height,
            max_texture_size: self.transport.max_texture_size,
            presentation_feedback: false,
        }
    }
    fn upload(&mut self, image: ImageUpload<'_>) -> Result<(), Error> {
        // Check all extents before products, including the replacement path
        // which intentionally bypasses allocation of a second texture.
        let pixel_count = image.validate_extent(self.transport.max_texture_size)?;
        if image.id == ImageId::FONT {
            let glyphs = image.glyphs.ok_or(Error::Invalid)?;
            if glyphs.0.is_empty()
                || glyphs.0.len() > 8192
                || glyphs.0.iter().any(|&(x, y, w, h)| {
                    u32::from(x) + u32::from(w) > image.width
                        || u32::from(y) + u32::from(h) > image.height
                })
            {
                return Err(Error::Invalid);
            }
        } else if image.glyphs.is_some() {
            return Err(Error::Invalid);
        }

        if self.flights.iter().any(Option::is_some) {
            return Err(Error::Busy);
        }
        let (format, bpp, length) = match image.pixels {
            ImagePixels::Alpha(p) => (64, 1, p.len()),
            ImagePixels::AlphaRuns(p) => {
                gen_graphics::alpha::Runs::new(p, pixel_count)?;
                (64, 1, pixel_count)
            }
            ImagePixels::Rgba(p) => (67, 4, p.len()),
            ImagePixels::Xrgb(p) => (
                if image.id == ImageId::SCENE { 1 } else { 2 },
                4,
                p.len().checked_mul(4).ok_or(Error::Capacity)?,
            ),
        };
        if pixel_count.checked_mul(bpp).ok_or(Error::Capacity)? != length
            || image.logical_width == 0
            || image.logical_height == 0
        {
            return Err(Error::Invalid);
        }
        let row_bytes = (image.width as usize)
            .checked_mul(bpp)
            .ok_or(Error::Capacity)?;
        if row_bytes > 12288 * 4 {
            return Err(Error::Capacity);
        }
        if matches!(image.id, ImageId::SCENE | ImageId::VECTOR) || image.id.presentation() {
            self.erase_private_before_upload()?;
        }
        let mut texture =
            if let Some(existing) = self.textures.get(image.id.0 as usize).copied().flatten() {
                if !(matches!(
                    image.id,
                    ImageId::WALLPAPER | ImageId::VECTOR | ImageId::SCENE
                ) || image.id.presentation())
                    || (existing.width, existing.height, existing.format)
                        != (image.width, image.height, format)
                    || (existing.logical_width, existing.logical_height)
                        != (image.logical_width, image.logical_height)
                {
                    return Err(Error::Invalid);
                }
                existing
            } else {
                self.allocate(
                    image.id.0 as usize,
                    image.width,
                    image.height,
                    format,
                    image.id == ImageId::VECTOR || image.id.presentation(),
                )?
            };
        texture.set_mapping(image.logical_width, image.logical_height);
        self.textures[image.id.0 as usize] = Some(texture);
        // All readers are retired above. Clear before slot replacement, so a
        // different window can never inherit this slot's previous private SVG.
        if image.id.presentation() {
            let mut e = Encoder::new(self.wire);
            Self::begin(&mut e, texture, None, 0)?;
            self.transport.execute(e.words())?;
        }
        let rows = (48000 / row_bytes).max(1);
        let mut runs = match image.pixels {
            ImagePixels::AlphaRuns(p) => Some(gen_graphics::alpha::Runs::new(p, length)?),
            _ => None,
        };
        for y in (0..image.height as usize).step_by(rows) {
            let h = rows.min(image.height as usize - y);
            let bytes = h * row_bytes;
            let mut data = [0u32; 12288];
            if bytes > data.len() * 4 {
                return Err(Error::Capacity);
            }
            match image.pixels {
                ImagePixels::AlphaRuns(_) => {
                    let runs = runs.as_mut().ok_or(Error::Invalid)?;
                    for i in 0..bytes {
                        data[i / 4] |=
                            u32::from(runs.next_alpha().ok_or(Error::Invalid)?) << ((i % 4) * 8);
                    }
                }
                ImagePixels::Xrgb(p) => {
                    let input = &p[y * image.width as usize..(y + h) * image.width as usize];
                    if image.id == ImageId::SCENE {
                        for (out, pixel) in data[..bytes / 4].iter_mut().zip(input) {
                            *out = *pixel | 0xff00_0000;
                        }
                    } else {
                        data[..bytes / 4].copy_from_slice(input);
                    }
                }
                ImagePixels::Alpha(p) | ImagePixels::Rgba(p) => {
                    for (i, byte) in p[y * row_bytes..(y + h) * row_bytes].iter().enumerate() {
                        data[i / 4] |= u32::from(*byte) << ((i % 4) * 8);
                    }
                }
            }
            let mut e = Encoder::new(self.wire);
            e.command_parts(
                9,
                0,
                &[
                    texture.resource,
                    0,
                    2,
                    row_bytes as u32,
                    bytes as u32,
                    0,
                    y as u32,
                    0,
                    image.width,
                    h as u32,
                    1,
                ],
                &data[..bytes.div_ceil(4)],
            )?;
            self.transport.execute(e.words())?;
        }
        if let Some(glyphs) = image.glyphs {
            self.font = glyphs;
        }
        Ok(())
    }
    fn prepare(&mut self, frame: &SceneFrame<'_>, lease: FrameLease) -> Result<Prepared, Error> {
        let began = timer::microseconds();
        let copied_before = self.transport.copied_us;
        self.transport.poll()?;
        if frame.epoch != self.epoch {
            return Err(Error::Invalid);
        }
        if lease.output >= 3 || lease.token.epoch != frame.epoch || self.blank.is_some() {
            return Err(Error::Invalid);
        }
        if self.flights.iter().all(Option::is_some) {
            return Err(Error::Busy);
        }
        let buffer = lease.output;
        let commands = frame.commands()?;
        let divisor = commands
            .iter()
            .find_map(|c| {
                if let Command::Blur { divisor, .. } = c {
                    Some(*divisor)
                } else {
                    None
                }
            })
            .unwrap_or(self.divisor);
        if !matches!(divisor, 4 | 8 | 16) {
            return Err(Error::Invalid);
        }
        let lookup = |id: ImageId| {
            self.textures
                .get(gen_graphics::batch::texture_key(id, divisor)?)
                .copied()
                .flatten()
                .ok_or(Error::Invalid)
        };
        let mut e = Encoder::new(self.wire);
        PipelineState::GEOMETRY.bind(&mut e, None)?;
        if self.clear_private {
            for output in self.outputs {
                Self::begin(&mut e, output, None, 0)?;
            }
            for key in PRIVATE_TEXTURES {
                if let Some(texture) = self.textures[key] {
                    Self::begin(&mut e, texture, None, 0)?;
                }
            }
        }
        let mut upload = UploadCursor {
            resource: INSTANCES + buffer as u32,
            offset: 0,
        };
        let mut active_pipeline = PipelineState::GEOMETRY;
        let mut target_id = ImageId::OUTPUT;
        for step in Batches::new(commands, BATCH)? {
            match step {
                Step::Draw(draws) => {
                    let pipeline = PipelineState::for_pipeline(draws.pipeline());
                    let texture = lookup(draws.source())?;
                    let backdrop = lookup(draws.secondary_source())?;
                    if pipeline != active_pipeline {
                        pipeline.bind(&mut e, Some(active_pipeline))?;
                        active_pipeline = pipeline;
                    }
                    let destination = if target_id == ImageId::OUTPUT {
                        self.outputs[buffer]
                    } else {
                        lookup(target_id)?
                    };
                    Self::instances(&mut e, draws.len(), texture, backdrop, &mut upload, |out| {
                        for draw in draws.draws() {
                            if draw.primitive == Primitive::Glass
                                && (destination.resource == texture.resource
                                    || destination.resource == backdrop.resource
                                    || (texture.logical_width, texture.logical_height)
                                        != self.logical
                                    || (backdrop.logical_width, backdrop.logical_height)
                                        != self.logical)
                            {
                                return Err(Error::Invalid);
                            }
                            if draw.primitive == Primitive::Layer
                                && (destination.resource == texture.resource
                                    || draw.source.x as i64 + draw.source.w as i64
                                        > texture.logical_width as i64
                                    || draw.source.y as i64 + draw.source.h as i64
                                        > texture.logical_height as i64)
                            {
                                return Err(Error::Invalid);
                            }
                            // Resolved resources include quality-level aliases.
                            // Keep every sampling check before frame publication.
                            if draw.primitive == Primitive::Backdrop
                                && (destination.resource == texture.resource
                                    || destination.resource == backdrop.resource
                                    || draw.bounds.w as u32 != self.logical.0
                                    || draw.bounds.h as u32 != self.logical.1
                                    || (texture.logical_width, texture.logical_height)
                                        != self.logical
                                    || (backdrop.logical_width, backdrop.logical_height)
                                        != self.logical)
                            {
                                return Err(Error::Invalid);
                            }
                            out.extend(Instance::new(draw, &self.font)?.words())?;
                        }
                        Ok(())
                    })?;
                }
                Step::Begin { target, clear } => {
                    target_id = target;
                    let output = target == ImageId::OUTPUT;
                    Self::begin(
                        &mut e,
                        if output {
                            self.outputs[buffer]
                        } else {
                            lookup(target)?
                        },
                        if output { Some(&self.viewport) } else { None },
                        clear,
                    )?;
                }
                Step::Blur {
                    source,
                    target,
                    radius,
                    ..
                } => {
                    Self::blur(
                        &mut e,
                        lookup(source)?,
                        lookup(ImageId::BLUR_SCRATCH)?,
                        lookup(target)?,
                        radius,
                        self.viewport.width as f32 / self.logical.0 as f32,
                        &self.font,
                        &mut upload,
                    )?;
                    active_pipeline = PipelineState::GEOMETRY;
                    target_id = target;
                }
            }
        }
        // Split only at command boundaries. Validate everything before notifying
        // the device, so capacity failure cannot publish half an interface.
        let words = e.words();
        let mut packets = [(0, 0); MAX_PACKETS - 2];
        let mut n = 0;
        let mut start = 0;
        let mut at = 0;
        while at < words.len() {
            let length = (words[at] >> 16) as usize + 1;
            if length > PACKET_WORDS || at + length > words.len() {
                return Err(Error::Invalid);
            }
            if at + length - start > PACKET_WORDS {
                if n == packets.len() {
                    return Err(Error::Capacity);
                }
                packets[n] = (start, at);
                n += 1;
                start = at;
            }
            at += length;
        }
        if start < at {
            if n == packets.len() {
                return Err(Error::Capacity);
            }
            packets[n] = (start, at);
            n += 1;
        }
        if n == 0 || self.transport.free_count() < n + 2 {
            return Err(Error::Busy);
        }
        let encoded = timer::microseconds();
        Ok(Prepared {
            lease,
            packets,
            n,
            divisor,
            began,
            copied_before,
            encoded,
        })
    }
    fn invalidate(&mut self, epoch: u64) -> Result<(), Error> {
        if epoch <= self.epoch {
            return Err(Error::Invalid);
        }
        self.epoch = epoch;
        self.wire.fill(0);
        self.clear_private = true;
        // Queue a public blank before the next frame, even under backpressure.
        // Previous render work remains owned until its completion is checked.
        if self.blank.is_none() {
            let ticket = self.transport.submit(0x103, 0, false, &[0; 6], &[])?;
            self.blank = Some((ticket, timer::ticks()));
        }
        Ok(())
    }
}

pub struct Prepared {
    lease: FrameLease,
    packets: [(usize, usize); MAX_PACKETS - 2],
    n: usize,
    divisor: u8,
    began: u64,
    copied_before: u64,
    encoded: u64,
}
impl Presenter for VirglDevice {
    fn ready(&mut self) -> Result<bool, Error> {
        self.transport.poll()?;
        self.poll_blank()?;
        Ok(self.blank.is_none() && self.flights.iter().any(Option::is_none))
    }
    fn present(&mut self, prepared: Prepared) -> Result<(), Error> {
        let Prepared {
            lease,
            packets,
            n,
            divisor,
            began,
            copied_before,
            encoded,
        } = prepared;
        if lease.token.epoch != self.epoch || self.blank.is_some() {
            return Err(Error::Invalid);
        }
        let slot = self
            .flights
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Busy)?;
        let token = lease.token;
        let buffer = lease.output;
        let words = &self.wire[..packets[n - 1].1];
        let mut tickets = [None; MAX_PACKETS];
        let mut payloads = [[0; 6]; MAX_PACKETS];
        for (i, &(start, end)) in packets[..n].iter().enumerate() {
            payloads[i][0] = ((end - start) * 4) as u32;
        }
        let output = self.outputs[buffer];
        payloads[n] = [0, 0, output.width, output.height, 0, output.resource];
        payloads[n + 1] = [0, 0, output.width, output.height, output.resource, 0];
        let mut requests = [Request::EMPTY; MAX_PACKETS];
        for (i, &(start, end)) in packets[..n].iter().enumerate() {
            requests[i] = Request {
                kind: 0x207,
                context: CONTEXT,
                fenced: i == n - 1,
                payload: &payloads[i][..2],
                tail: &words[start..end],
            };
        }
        for (i, kind) in [(n, 0x103), (n + 1, 0x104)] {
            requests[i] = Request {
                kind,
                payload: &payloads[i],
                ..Request::EMPTY
            };
        }
        self.transport
            .submit_batch(&requests[..n + 2], &mut tickets[..n + 2])?;
        self.flights[slot] = Some(InFlight {
            token,
            tickets,
            fence: tickets[n - 1].expect("published frame fence"),
            since: timer::ticks(),
        });
        self.front = Some(buffer);
        self.divisor = divisor;
        self.epoch = token.epoch;
        self.clear_private = false;
        let transfer_us = self.transport.copied_us - copied_before;
        self.cost = gen_graphics::SubmissionCost {
            encode_us: encoded - began,
            transfer_us,
            queue_us: timer::microseconds()
                .saturating_sub(encoded)
                .saturating_sub(transfer_us),
            requests: (n + 2) as u32,
            notifications: 1,
        };
        Ok(())
    }
    fn poll_event(&mut self) -> Result<Option<FrameEvent>, Error> {
        self.transport.poll()?;
        self.poll_blank()?;
        for slot in &mut self.flights {
            let Some(frame) = *slot else {
                continue;
            };
            if self.transport.done(frame.fence)
                && frame
                    .tickets
                    .iter()
                    .flatten()
                    .all(|t| self.transport.done(*t))
            {
                for ticket in frame.tickets.into_iter().flatten() {
                    self.transport.release(ticket)?;
                }
                *slot = None;
                return Ok(Some(FrameEvent {
                    token: frame.token,
                    rendered: true,
                    scanout: ScanoutEvent::Accepted,
                }));
            }
            if timer::ticks().saturating_sub(frame.since) > timer::frequency() / 2 {
                return Err(Error::Timeout);
            }
        }
        Ok(None)
    }
}
impl VirglDevice {
    fn poll_blank(&mut self) -> Result<(), Error> {
        if let Some((ticket, since)) = self.blank {
            if self.transport.done(ticket) {
                self.transport.release(ticket)?;
                self.blank = None;
            } else if timer::ticks().saturating_sub(since) > timer::frequency() / 2 {
                return Err(Error::Timeout);
            }
        }
        Ok(())
    }
}
