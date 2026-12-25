//! G71/v6 framebuffer and texture descriptors, without MMIO or allocation.
//!
//! A range describes an existing GPU mapping supplied by the trusted BSP. It
//! neither creates that mapping nor grants DMA authority. The controller still
//! owns publication, completion, cache maintenance and retirement.
use gen_graphics::{
    GraphicsError as Error, MAX_GPU_BYTES,
    resources::{Content, Format, SurfaceDescriptor},
};

pub mod geometry;
pub mod raster;
pub mod tiler;
pub mod varyings;
pub mod vertex;

pub const GPU_ID: u32 = 0x60a00002;
pub const FRAMEBUFFER_WORDS: usize = 24;
pub const SAMPLE_BYTES: usize = 256;
const VA_LIMIT: u64 = 1 << 48;
// Encoding limits only, not a claim about the physical device's capabilities.
const MAX_DIMENSION: u32 = 1 << 16;

pub(super) fn permits_content(content: Content, epoch: Option<u64>) -> bool {
    match content {
        Content::Public => true,
        Content::Private { epoch: owner } => epoch == Some(owner),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuRange {
    start: u64,
    bytes: usize,
}
impl GpuRange {
    pub fn new(start: u64, bytes: usize) -> Result<Self, Error> {
        if start == 0 || !start.is_multiple_of(4096) || bytes == 0 || !bytes.is_multiple_of(4096) {
            return Err(Error::Invalid);
        }
        if bytes > MAX_GPU_BYTES || start.checked_add(bytes as u64).is_none_or(|v| v > VA_LIMIT) {
            return Err(Error::Capacity);
        }
        Ok(Self { start, bytes })
    }
    pub(super) fn address(
        self,
        offset: usize,
        bytes: usize,
        alignment: usize,
    ) -> Result<u64, Error> {
        if !offset.is_multiple_of(alignment) {
            return Err(Error::Invalid);
        }
        if offset.checked_add(bytes).is_none_or(|v| v > self.bytes) {
            return Err(Error::Capacity);
        }
        Ok(self.start + offset as u64)
    }
    pub(super) fn overlaps(self, other: Self) -> bool {
        self.start < other.start + other.bytes as u64
            && other.start < self.start + self.bytes as u64
    }
    pub(super) const fn end(self) -> u64 {
        self.start + self.bytes as u64
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ClearRequest {
    pub surface: SurfaceDescriptor,
    pub pixel_offset: usize,
    pub framebuffer_offset: usize,
    pub sample_offset: usize,
    /// Packed RGBA8 bytes, without an implicit color-space conversion.
    pub rgba8: u32,
}

/// Fully checked immutable staging data. No hardware is touched by construction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClearFramebuffer {
    words: [u64; FRAMEBUFFER_WORDS],
    fragment: [u64; 4],
}

/// Filtering and coordinate units are explicit; neither changes colour space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    Nearest,
    Linear,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coordinates {
    Texels,
    Normalized,
}

#[derive(Clone, Copy, Debug)]
pub struct TextureRequest {
    pub surface: SurfaceDescriptor,
    pub pixel_offset: usize,
    pub descriptor_offset: usize,
    pub plane_offset: usize,
    pub sampler_offset: usize,
    pub filter: Filter,
    pub coordinates: Coordinates,
}

/// One validated linear source and its clamped sampler. No allocation,
/// shader compilation, GPU publication or authority to create a mapping.
/// Public constructors are restricted to diagnostic mappings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinearTexture {
    texture: [u64; 4],
    plane: [u64; 2],
    sampler: [u64; 4],
    addresses: [u64; 3],
}
impl LinearTexture {
    pub fn new(
        gpu_id: u32,
        pixels: GpuRange,
        commands: GpuRange,
        request: TextureRequest,
    ) -> Result<Self, Error> {
        Self::in_epoch(gpu_id, pixels, commands, request, None)
    }
    pub(in crate::gpu) fn in_epoch(
        gpu_id: u32,
        pixels: GpuRange,
        commands: GpuRange,
        request: TextureRequest,
        epoch: Option<u64>,
    ) -> Result<Self, Error> {
        if gpu_id != GPU_ID || !permits_content(request.surface.content, epoch) {
            return Err(Error::Unsupported);
        }
        let bytes = request.surface.bytes(MAX_DIMENSION)?;
        if !request.surface.stride_bytes.is_multiple_of(64) || pixels.overlaps(commands) {
            return Err(Error::Invalid);
        }
        // v6 row/surface strides are signed 32-bit fields. The full last row
        // must fit, including padding that may be fetched by the texture unit.
        let stride = i32::try_from(request.surface.stride_bytes).map_err(|_| Error::Capacity)?;
        let extent = i32::try_from(bytes).map_err(|_| Error::Capacity)?;
        let source = pixels.address(request.pixel_offset, bytes, 64)?;
        let regions = [
            (commands.address(request.descriptor_offset, 32, 32)?, 32),
            (commands.address(request.plane_offset, 16, 16)?, 16),
            (commands.address(request.sampler_offset, 32, 32)?, 32),
        ];
        for (i, &(start, size)) in regions.iter().enumerate() {
            for &(other, other_size) in &regions[..i] {
                if start < other + other_size && other < start + size {
                    return Err(Error::Invalid);
                }
            }
        }
        let addresses = regions.map(|(start, _)| start);
        // v6 format component order converts memory to RGBA before the
        // view swizzle. Glyph coverage is read from red by texture.frag.
        let format = match request.surface.format {
            Format::Rgba8 => 0xbb688,  // RGBA
            Format::Bgra8 => 0xbb60a,  // BGRA
            Format::Xrgb8 => 0xbba0a,  // BGR1, ignore the padding byte
            Format::Alpha8 => 0xa3b20, // R001
        };
        let texture = [
            0x22 | (format << 10)
                | (u64::from(request.surface.width - 1) << 32)
                | (u64::from(request.surface.height - 1) << 48),
            0x2688, // RGBA, linear layout, one level/sample
            addresses[1],
            0, // one array layer, depth one
        ];
        let plane = [source, stride as u64 | ((extent as u64) << 32)];
        let mut sampler = [0; 4];
        sampler[0] = 0x04299901; // clamped edge, round-to-even, no cube/mipmap
        if request.coordinates == Coordinates::Normalized {
            sampler[0] |= 1 << 25;
        }
        if request.filter == Filter::Nearest {
            sampler[0] |= (1 << 27) | (1 << 28);
        }
        Ok(Self {
            texture,
            plane,
            sampler,
            addresses,
        })
    }
    pub fn texture_words(&self) -> &[u64; 4] {
        &self.texture
    }
    pub fn plane_words(&self) -> &[u64; 2] {
        &self.plane
    }
    pub fn sampler_words(&self) -> &[u64; 4] {
        &self.sampler
    }
    /// Texture, surface-plane and sampler addresses inside the command owner.
    pub const fn addresses(&self) -> [u64; 3] {
        self.addresses
    }
}

impl ClearFramebuffer {
    pub fn new(
        gpu_id: u32,
        pixels: GpuRange,
        commands: GpuRange,
        request: ClearRequest,
    ) -> Result<Self, Error> {
        Self::in_epoch(gpu_id, pixels, commands, request, None)
    }
    pub(in crate::gpu) fn in_epoch(
        gpu_id: u32,
        pixels: GpuRange,
        commands: GpuRange,
        request: ClearRequest,
        epoch: Option<u64>,
    ) -> Result<Self, Error> {
        if gpu_id != GPU_ID
            || !matches!(request.surface.format, Format::Rgba8 | Format::Bgra8)
            || !permits_content(request.surface.content, epoch)
        {
            return Err(Error::Unsupported);
        }
        let bytes = request.surface.bytes(MAX_DIMENSION)?;
        if !request.surface.stride_bytes.is_multiple_of(64) || pixels.overlaps(commands) {
            return Err(Error::Invalid);
        }
        let stride = u32::try_from(request.surface.stride_bytes).map_err(|_| Error::Capacity)?;
        let target = pixels.address(request.pixel_offset, bytes, 64)?;
        let fb = commands.address(request.framebuffer_offset, FRAMEBUFFER_WORDS * 8, 64)?;
        let samples = commands.address(request.sample_offset, SAMPLE_BYTES, 64)?;
        if fb < samples + SAMPLE_BYTES as u64 && samples < fb + (FRAMEBUFFER_WORDS * 8) as u64 {
            return Err(Error::Invalid);
        }
        let max_x = u64::from(request.surface.width - 1);
        let max_y = u64::from(request.surface.height - 1);
        let extent = max_x | (max_y << 16);
        let color = u64::from(request.rgba8) | (u64::from(request.rgba8) << 32);
        let mut words = [0; FRAMEBUFFER_WORDS];
        words[2] = samples;
        words[4] = extent; // inclusive full-surface bounds, minimum (0, 0)
        words[5] = 0x01001080_00000000 | extent; // one 256-pixel tile buffer
        words[6] = 0x00010000; // D24 encoding only; depth/stencil disabled
        // The tile buffer and clear value stay RGBA. Only writeback permutes
        // red/blue for BGRA memory. The inverse BGRA swizzle is itself BGRA.
        let swizzle = if request.surface.format == Format::Bgra8 {
            0x60a
        } else {
            0x688
        };
        words[16] = 0x80008899_04000000 | (swizzle << 48);
        words[20] = target;
        words[21] = u64::from(stride);
        words[22] = color;
        words[23] = color;
        Ok(Self {
            words,
            // Fragment bounds are 16x16 tile coordinates, not pixel bounds.
            fragment: [((max_x / 16) | ((max_y / 16) << 16)) << 32, fb | 1, 0, 0],
        })
    }
    pub fn words(&self) -> &[u64; FRAMEBUFFER_WORDS] {
        &self.words
    }
    pub fn fragment_payload(&self) -> &[u64; 4] {
        &self.fragment
    }
    /// Bind a validated tiler of exactly this extent. This immutable staging
    /// cannot initialize or reset its mutable workspace after publication.
    pub fn with_tiler(mut self, workspace: &tiler::Workspace) -> Result<Self, Error> {
        let extent = [
            ((self.words[4] & 0xffff) + 1) as u32,
            (((self.words[4] >> 16) & 0xffff) + 1) as u32,
        ];
        if workspace.extent() != extent || self.words[0] != 0 {
            return Err(Error::Invalid);
        }
        self.words[7] = workspace.addresses()[1];
        Ok(self)
    }
    /// Trusted pre-frame bindings occupy three complete Draw descriptors.
    /// Still no tiler or access to an application-provided address.
    pub(super) fn with_pre_frame(
        mut self,
        commands: GpuRange,
        offset: usize,
    ) -> Result<Self, Error> {
        let draw = commands.address(offset, 384, 64)?;
        let fb = self.fragment[1] & !63;
        for (start, bytes) in [(fb, FRAMEBUFFER_WORDS * 8), (self.words[2], SAMPLE_BYTES)] {
            if draw < start + bytes as u64 && start < draw + 384 {
                return Err(Error::Invalid);
            }
        }
        self.words[0] = 1; // Pre Frame 0: ALWAYS
        self.words[3] = draw;
        Ok(self)
    }
}
