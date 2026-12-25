//! Display geometry and bounded memory accounting, independent of any board.
//! Physical pixels never double as UI units. Boards own addresses and mapping
//! policy; the software compositor owns its logical rendering budget.
mod drain;
pub use drain::Drain;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Layout {
    Adaptive,
    Classic,
    Desktop,
}
/// Panel illumination is independent of painting a black framebuffer. Apply
/// after presentation so waking cannot expose the previously visible app.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Power {
    pub on: bool,
    pub brightness: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DisplayConfig {
    pub width: usize,
    pub height: usize,
    pub logical_width: usize,
    pub logical_height: usize,
    pub layout: Layout,
}
impl DisplayConfig {
    pub const LOGICAL_WIDTH: usize = 480;
    pub const MIN_HEIGHT: usize = 800;
    pub const MAX_HEIGHT: usize = 1200;
    pub const MAX_PIXELS: usize = 8_388_608;

    /// Current portrait shell: from 480x800 to 2160x4096, at most 8 Mpixels.
    /// The tall aspect limit bounds compositor caches without consuming the
    /// cryptographic heap. No silent downgrade to a different physical mode.
    pub const fn new(width: usize, height: usize, layout: Layout) -> Result<Self, &'static str> {
        if matches!(layout, Layout::Desktop) {
            // Explicit ultrawide at the same nominal 150% desktop density.
            // Quarter-size blur needs multiples of four. The uniform scaler
            // leaves one physical pixel per side, preserving exact proportions.
            if width == 3440 && height == 1440 {
                return Ok(Self {
                    width,
                    height,
                    logical_width: 2292,
                    logical_height: 960,
                    layout,
                });
            }
            // Full HD uses an explicit 150% desktop density. Physical scanout
            // remains 1920x1080; the existing viewport/scaler also transforms
            // input. Both the 8 MiB GOP shadow and 32 MiB compositor stay bounded.
            if width == 1920 && height == 1080 {
                return Ok(Self {
                    width,
                    height,
                    logical_width: 1280,
                    logical_height: 720,
                    layout,
                });
            }
            if width < 800
                || width > 1600
                || height < 600
                || height > 1000
                || width < height
                || !width.is_multiple_of(4)
                || !height.is_multiple_of(4)
            {
                return Err(
                    "desktop: native landscape 800x600..1600x1000 (multiples of four), or 1920x1080 / 3440x1440 at 150%",
                );
            }
            return Ok(Self {
                width,
                height,
                logical_width: width,
                logical_height: height,
                layout,
            });
        }
        if width < 480 || width > 2160 || height < 800 || height > 4096 {
            return Err("display dimensions: width 480..2160, height 800..4096 required");
        }
        if height < width || height * 2 > width * 5 {
            return Err("portrait display with aspect ratio between 1:1 and 1:2.5 required");
        }
        if width * height > Self::MAX_PIXELS {
            return Err("display exceeds the 8 Mpixel software framebuffer budget");
        }
        // Round to a multiple of four for the cached quarter-size blur. The
        // viewport preserves circles and proportions, including rounding margins.
        let logical_height = match layout {
            Layout::Desktop => return Err("desktop handled separately"),
            Layout::Classic => Self::MIN_HEIGHT,
            Layout::Adaptive => {
                let rounded = ((height * Self::LOGICAL_WIDTH + width * 2) / (width * 4)) * 4;
                if rounded < Self::MIN_HEIGHT {
                    Self::MIN_HEIGHT
                } else {
                    rounded
                }
            }
        };
        if logical_height > Self::MAX_HEIGHT {
            return Err("display exceeds the logical compositor budget");
        }
        Ok(Self {
            width,
            height,
            logical_width: Self::LOGICAL_WIDTH,
            logical_height,
            layout,
        })
    }
    pub const fn framebuffer_bytes(self) -> usize {
        self.width * self.height * 4
    }
    pub const fn stride_bytes(self) -> usize {
        self.width * 4
    }
    pub const fn logical_pixels(self) -> usize {
        self.logical_width * self.logical_height
    }
    pub const fn compositor_bytes(self) -> usize {
        // Frame, backdrops, blur, lens, bounded thumbnails and public optical geometry.
        (self.logical_pixels() * 4
            + self.logical_pixels() / 8
            + 160 * 160
            + self.private_source_pixels()
            + gen_graphics::glass::cache_layout::WORDS)
            * 4
    }
    /// Retired thumbnail storage serves one sharp, composed private source.
    /// Desktop owns a full logical source rather than undersized thumbnails.
    pub const fn private_source_pixels(self) -> usize {
        if matches!(self.layout, Layout::Desktop) {
            self.logical_pixels()
        } else {
            6 * 304 * (self.logical_height * 304 / self.logical_width)
        }
    }
    pub const fn compositor_budget(self) -> usize {
        if matches!(self.layout, Layout::Desktop) {
            if self.width == 3440 && self.height == 1440 {
                48 * 1024 * 1024
            } else {
                32 * 1024 * 1024
            }
        } else {
            16 * 1024 * 1024
        }
    }
    pub const fn presentation_budget(self) -> usize {
        if matches!(self.layout, Layout::Desktop) {
            8 * 1024 * 1024
        } else {
            0
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DmaLayout {
    pub scratch_offset: usize,
    pub reserved_bytes: usize,
}
impl DmaLayout {
    /// Align scratch separately from pixels, then round the mapping to the
    /// board's block size. Reject overflow and insufficient reservations.
    pub const fn new(
        framebuffer_bytes: usize,
        scratch_bytes: usize,
        block: usize,
        budget: usize,
    ) -> Result<Self, &'static str> {
        if framebuffer_bytes == 0 || scratch_bytes == 0 || block < 4096 || !block.is_power_of_two()
        {
            return Err("invalid DMA alignment or empty buffers");
        }
        let Some(end) = framebuffer_bytes.checked_add(4095) else {
            return Err("framebuffer overflow");
        };
        let scratch_offset = end & !4095;
        let Some(end) = scratch_offset.checked_add(scratch_bytes) else {
            return Err("scratch overflow");
        };
        let Some(end) = end.checked_add(block - 1) else {
            return Err("DMA reservation overflow");
        };
        let reserved_bytes = end & !(block - 1);
        if reserved_bytes > budget {
            return Err("DMA budget exceeded");
        }
        Ok(Self {
            scratch_offset,
            reserved_bytes,
        })
    }
}

const fn dimension(value: Option<&str>, default: usize) -> usize {
    let Some(value) = value else { return default };
    let bytes = value.as_bytes();
    assert!(
        !bytes.is_empty() && bytes.len() <= 4,
        "invalid display dimension"
    );
    let mut number = 0;
    let mut i = 0;
    while i < bytes.len() {
        assert!(
            bytes[i] >= b'0' && bytes[i] <= b'9',
            "display dimension must be decimal"
        );
        number = number * 10 + (bytes[i] - b'0') as usize;
        i += 1;
    }
    number
}

/// Selected by the launcher before compilation. Cargo tracks these environment
/// inputs for every consumer, so UI, display and touch share one configuration.
pub const ACTIVE: DisplayConfig = {
    let layout = match option_env!("GEN_OS_DISPLAY_LAYOUT") {
        None => Layout::Adaptive,
        Some(s) => match s.as_bytes() {
            b"adaptive" => Layout::Adaptive,
            b"classic" => Layout::Classic,
            b"desktop" => Layout::Desktop,
            _ => panic!("GEN_OS_DISPLAY_LAYOUT must be adaptive, classic or desktop"),
        },
    };
    match DisplayConfig::new(
        dimension(option_env!("GEN_OS_DISPLAY_WIDTH"), 480),
        dimension(option_env!("GEN_OS_DISPLAY_HEIGHT"), 800),
        layout,
    ) {
        Ok(config) => config,
        Err(reason) => panic!("{}", reason),
    }
};
