//! Bounded, device-independent graphics contracts. No allocation, MMIO or app ABI.
#![no_std]
#![forbid(unsafe_code)]

pub mod alpha;
pub mod batch;
pub mod coverage;
pub mod cpu;
pub mod device;
pub mod glass;
pub mod instance;
pub mod pacing;
pub mod resources;
pub mod shader;
pub mod submission;
pub mod supervisor;
pub mod telemetry;
pub mod virgl;
pub mod virtio;
pub mod wallpaper;

pub const MAX_COMMANDS: usize = 8192;
pub const MAX_GPU_BYTES: usize = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        self.w > 0
            && self.h > 0
            && x >= self.x
            && y >= self.y
            && i64::from(x) < i64::from(self.x) + i64::from(self.w)
            && i64::from(y) < i64::from(self.y) + i64::from(self.h)
    }
    pub fn inset(self, n: i32) -> Self {
        Self::new(
            self.x.saturating_add(n),
            self.y.saturating_add(n),
            self.w.saturating_sub(n.saturating_mul(2)),
            self.h.saturating_sub(n.saturating_mul(2)),
        )
    }
    pub fn intersection(self, other: Self) -> Self {
        let left = i64::from(self.x).max(i64::from(other.x));
        let top = i64::from(self.y).max(i64::from(other.y));
        let right = (i64::from(self.x) + i64::from(self.w.max(0)))
            .min(i64::from(other.x) + i64::from(other.w.max(0)))
            .max(left);
        let bottom = (i64::from(self.y) + i64::from(self.h.max(0)))
            .min(i64::from(other.y) + i64::from(other.h.max(0)))
            .max(top);
        Self::new(
            left as i32,
            top as i32,
            (right - left).min(i64::from(i32::MAX)) as i32,
            (bottom - top).min(i64::from(i32::MAX)) as i32,
        )
    }
}

/// System-owned resources, never supplied by applications.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ImageId(pub u16);
impl ImageId {
    pub const PRESENTATION_BASE: u16 = 40;
    pub const PRESENTATION_COUNT: u16 = 8;
    pub const fn presentation(self) -> bool {
        self.0 >= Self::PRESENTATION_BASE
            && self.0 < Self::PRESENTATION_BASE + Self::PRESENTATION_COUNT
    }
    pub const OUTPUT: Self = Self(0);
    pub const WALLPAPER: Self = Self(1);
    pub const FROST: Self = Self(2);
    pub const MODAL: Self = Self(3);
    pub const FONT: Self = Self(4);
    pub const LOGO: Self = Self(5);
    pub const SCENE: Self = Self(6);
    pub const BLUR_SCRATCH: Self = Self(7);
    /// Bounded private application vector atlas, uploaded only between GPU readers.
    pub const VECTOR: Self = Self(15);
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(u8)]
pub enum Primitive {
    #[default]
    Rounded,
    Ring,
    Line,
    Halo,
    Image,
    Glyph,
    Glass,
    /// Opaque system wallpaper: mix WALLPAPER/FROST, then darken, in one pass.
    /// Parameters 0/1 are blur/darkness bytes; geometry covers the full canvas.
    Backdrop,
    /// Untinted retained page, premultiplied, at native 1:1 logical scale.
    /// Adjacent crops share raster edges; no artificial antialiasing at seams.
    Layer,
    /// Exterior-only rounded shadow. Parameters are outer radius and spread;
    /// the inner rounded shape remains untouched, including during fades.
    Shadow,
}

/// Logical geometry in integers (stroke/ring parameters use Q8). Backend shaders
/// rasterize at the physical definition; clips are always in screen coordinates.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Draw {
    pub primitive: Primitive,
    pub bounds: Rect,
    pub clip: Rect,
    pub top: u32,
    pub bottom: u32,
    pub alpha: u8,
    pub parameters: [i32; 6],
    pub image: ImageId,
    pub source: Rect,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Draw(Draw),
    Begin {
        target: ImageId,
        clear: u32,
    },
    Blur {
        source: ImageId,
        target: ImageId,
        radius: u8,
        divisor: u8,
    },
}
impl Command {
    pub const EMPTY: Self = Self::Begin {
        target: ImageId::OUTPUT,
        clear: 0,
    };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GraphicsError {
    Capacity,
    Invalid,
    Unsupported,
    Busy,
    DeviceLost,
    Timeout,
}

/// Overflow invalidates the whole frame: a partially recorded security overlay
/// must never be displayed. Storage is borrowed from a fixed arena.
pub struct SceneFrame<'a> {
    commands: &'a mut [Command],
    len: usize,
    failed: bool,
    pub epoch: u64,
}
pub trait Painter {
    fn push(&mut self, command: Command);
}
impl Painter for SceneFrame<'_> {
    fn push(&mut self, command: Command) {
        Self::push(self, command);
    }
}
impl<'a> SceneFrame<'a> {
    pub fn new(commands: &'a mut [Command], epoch: u64) -> Self {
        Self {
            commands,
            len: 0,
            failed: false,
            epoch,
        }
    }
    /// Reborrow a previously validated recording in its exclusive arena.
    /// No other writer may replace its contents between preparation/submission.
    pub fn recorded(
        commands: &'a mut [Command],
        len: usize,
        epoch: u64,
    ) -> Result<Self, GraphicsError> {
        if len > commands.len() || len > MAX_COMMANDS {
            return Err(GraphicsError::Capacity);
        }
        Ok(Self {
            commands,
            len,
            failed: false,
            epoch,
        })
    }
    pub fn push(&mut self, command: Command) {
        if self.failed {
            return;
        }
        if self.len == self.commands.len() || self.len == MAX_COMMANDS {
            self.failed = true;
            return;
        }
        self.commands[self.len] = command;
        self.len += 1;
    }
    pub fn commands(&self) -> Result<&[Command], GraphicsError> {
        if self.failed {
            Err(GraphicsError::Capacity)
        } else {
            Ok(&self.commands[..self.len])
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct GraphicsCapabilities {
    /// Stable diagnostic name supplied by the driver, never inferred by the UI.
    pub backend: &'static str,
    pub accelerated: bool,
    pub width: u32,
    pub height: u32,
    pub max_texture_size: u32,
    pub presentation_feedback: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameToken {
    pub sequence: u64,
    pub epoch: u64,
    pub generation: u64,
}
#[derive(Clone, Copy)]
pub enum ImagePixels<'a> {
    Alpha(&'a [u8]),
    AlphaRuns(&'a [u8]),
    Rgba(&'a [u8]),
    Xrgb(&'a [u32]),
}
/// Immutable atlas metadata, independent of a font engine or UI implementation.
#[derive(Clone, Copy, Default)]
pub struct GlyphMap(pub &'static [(u16, u16, u16, u16)]);
impl GlyphMap {
    pub fn glyph(&self, index: usize) -> Option<Rect> {
        self.0
            .get(index)
            .map(|&(x, y, w, h)| Rect::new(x.into(), y.into(), w.into(), h.into()))
    }
}
pub struct ImageUpload<'a> {
    pub id: ImageId,
    pub width: u32,
    pub height: u32,
    pub logical_width: u32,
    pub logical_height: u32,
    pub pixels: ImagePixels<'a>,
    pub glyphs: Option<GlyphMap>,
}
/// Complete software composition handed to the same ordered presenter. The
/// borrowed logical pixels are copied before submission returns; no scanout
/// address, shader or application-provided resource identity crosses this API.
pub struct CpuFrame<'a> {
    pub pixels: &'a [u32],
    pub width: u32,
    pub height: u32,
    pub epoch: u64,
}
impl CpuFrame<'_> {
    pub fn validate(&self) -> Result<(), GraphicsError> {
        if self.width == 0
            || self.height == 0
            || self.width > 4096
            || self.height > 4096
            || (self.width as usize).checked_mul(self.height as usize) != Some(self.pixels.len())
        {
            return Err(GraphicsError::Invalid);
        }
        Ok(())
    }
}
impl ImageUpload<'_> {
    /// Validate before multiplying lengths or reserving storage. Font atlas
    /// coordinates are native texels (the 5x atlas is taller than 4096), while
    /// ordinary scene images keep the shared logical Canvas limit.
    pub fn validate_extent(&self, maximum: u32) -> Result<usize, GraphicsError> {
        let logical_max = if self.id == ImageId::FONT {
            maximum
        } else {
            4096
        };
        if self.width == 0
            || self.height == 0
            || self.width > maximum
            || self.height > maximum
            || self.logical_width == 0
            || self.logical_height == 0
            || self.logical_width > logical_max
            || self.logical_height > logical_max
        {
            return Err(GraphicsError::Invalid);
        }
        (self.width as usize)
            .checked_mul(self.height as usize)
            .ok_or(GraphicsError::Capacity)
    }
}
/// `completed` means rendering finished. It does not mean the host monitor has
/// scanned out the image. Backends must not manufacture presentation timestamps.
#[derive(Clone, Copy, Default)]
pub struct SubmissionCost {
    pub encode_us: u64,
    pub transfer_us: u64,
    pub queue_us: u64,
    pub requests: u32,
    pub notifications: u32,
}
pub trait GraphicsBackend {
    fn cpu_composition_supported(&self) -> bool {
        false
    }
    fn submit_cpu(&mut self, _frame: CpuFrame<'_>) -> Result<FrameToken, GraphicsError> {
        Err(GraphicsError::Unsupported)
    }
    /// Stop scanout and reset owned device resources after a fatal error.
    fn shutdown(&mut self) -> Result<(), GraphicsError>;
    /// Start bounded recovery. Pending retains ownership until the display
    /// driver proves both DMA retirement and a usable CPU presentation path.
    fn begin_recovery(&mut self) -> supervisor::Recovery {
        if self.shutdown().is_ok() {
            supervisor::Recovery::Pending
        } else {
            supervisor::Recovery::Unavailable
        }
    }
    fn capabilities(&self) -> GraphicsCapabilities;
    fn submission_cost(&self) -> SubmissionCost;
    fn submit(&mut self, frame: &SceneFrame<'_>) -> Result<FrameToken, GraphicsError>;
    fn completed(&mut self) -> Result<Option<FrameToken>, GraphicsError>;
    fn invalidate(&mut self, epoch: u64) -> Result<(), GraphicsError>;
    /// Stage an immutable asset, or replace WALLPAPER/VECTOR in the same
    /// reservation after all readers retire. Replacement keeps physical and
    /// logical extents and pixel format; Busy must not modify the resource.
    fn upload(&mut self, image: ImageUpload<'_>) -> Result<(), GraphicsError>;
    fn available(&mut self) -> Result<bool, GraphicsError>;
}
