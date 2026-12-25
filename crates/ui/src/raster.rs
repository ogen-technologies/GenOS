//! Bounded integer rasterizer. Every operation clips before addressing memory;
//! rounded coverage, glyph alpha and glass compositing share the same blend.
use crate::typography::{self, Font};

pub use gen_graphics::Rect;
pub use gen_graphics::cpu::blend;
use gen_graphics::cpu::{Kernel, Portable, blend_span, surface_span, wallpaper_span};
use gen_graphics::{Command, Draw, ImageId, Painter, Primitive};
mod coverage;
mod glass;
pub use glass::cache::{OpticalCache, Stats as OpticalCacheStats, WORDS as OPTICAL_CACHE_WORDS};
mod glyph;
mod halo;
mod rounded;
mod shadow;
mod stroke;
mod surface;
#[cfg(test)]
mod vector_tests;
mod wallpaper;

#[derive(Clone, Copy)]
pub enum Backdrop<'a> {
    Pixels(&'a [u32]),
    Texture(ImageId),
}
impl Backdrop<'_> {
    fn same_source(self, other: Self) -> bool {
        match (self, other) {
            (Self::Texture(a), Self::Texture(b)) => a == b,
            (Self::Pixels(a), Self::Pixels(b)) => core::ptr::eq(a, b),
            _ => false,
        }
    }
}

/// Semantic source policy, independent of texture IDs and private resource epochs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackdropClass {
    Wallpaper,
    ComposedContent,
}

/// Two already prepared, identically positioned sources. This carries no
/// pixels or cache ownership: the compositor retains and authorizes both.
#[derive(Clone, Copy)]
pub struct MaterialBackdrop<'a> {
    pub sharp: Backdrop<'a>,
    pub filtered: Backdrop<'a>,
    class: BackdropClass,
}
impl<'a> MaterialBackdrop<'a> {
    /// Public wallpaper may mix sharp and filtered detail according to material.
    pub const fn new(sharp: Backdrop<'a>, filtered: Backdrop<'a>) -> Self {
        Self {
            sharp,
            filtered,
            class: BackdropClass::Wallpaper,
        }
    }
    /// Composed text/content is transmitted only through the filtered endpoint;
    /// the sharp endpoint remains available for the optical rim's reflection.
    pub const fn composed(sharp: Backdrop<'a>, filtered: Backdrop<'a>) -> Self {
        Self {
            sharp,
            filtered,
            class: BackdropClass::ComposedContent,
        }
    }
    pub const fn single(source: Backdrop<'a>) -> Self {
        Self::new(source, source)
    }
    pub const fn class(self) -> BackdropClass {
        self.class
    }
    fn resolve(self, source: Backdrop<'a>) -> Self {
        if source.same_source(self.sharp) || source.same_source(self.filtered) {
            self
        } else if self.class == BackdropClass::ComposedContent {
            // A mismatched legacy argument must not bypass the content policy
            // and silently reintroduce an unfiltered private source.
            Self::composed(self.filtered, self.filtered)
        } else {
            Self::single(source)
        }
    }
}
impl<'a, const N: usize> From<&'a [u32; N]> for Backdrop<'a> {
    fn from(p: &'a [u32; N]) -> Self {
        Self::Pixels(p)
    }
}
impl<'a> From<&'a [u32]> for Backdrop<'a> {
    fn from(p: &'a [u32]) -> Self {
        Self::Pixels(p)
    }
}
impl<'a> From<&'a mut [u32]> for Backdrop<'a> {
    fn from(p: &'a mut [u32]) -> Self {
        Self::Pixels(p)
    }
}

const fn sqrt(n: u64) -> u32 {
    if n == 0 {
        return 0;
    }
    let mut x = 1u64 << ((64 - n.leading_zeros()).div_ceil(2));
    loop {
        let next = (x + n / x) / 2;
        if next >= x {
            return x as u32;
        }
        x = next;
    }
}

pub struct Canvas<'a> {
    painter: Option<&'a mut dyn Painter>,
    kernel: &'a dyn Kernel,
    optical: Option<&'a dyn glass::cache::Store>,
    material_backdrop: Option<MaterialBackdrop<'a>>,
    glass_style: gen_desktop::appearance::GlassStyle,
    wallpaper_offset: gen_graphics::wallpaper::Offset,
    transient_geometry: bool,
    graphics: gen_system::graphics::Mode,
    pixels: &'a mut [u32],
    width: usize,
    height: usize,
    clip: Rect,
    pub opacity: u8,
    pub offset_y: i32,
    pub offset_x: i32,
}
#[derive(Clone, Copy)]
struct SourceRow<'a> {
    pixels: &'a [u32],
    tint: u32,
    alpha: u8,
}
impl<'a> Canvas<'a> {
    pub fn recording(painter: &'a mut dyn Painter, width: usize, height: usize) -> Option<Self> {
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return None;
        }
        Some(Self {
            painter: Some(painter),
            kernel: &Portable,
            optical: None,
            material_backdrop: None,
            glass_style: gen_desktop::appearance::GlassStyle::DEFAULT,
            wallpaper_offset: gen_graphics::wallpaper::Offset { x: 0, y: 0 },
            transient_geometry: false,
            graphics: gen_system::graphics::Mode::Maximum,
            pixels: &mut [],
            width,
            height,
            clip: Rect::new(0, 0, width as i32, height as i32),
            opacity: 255,
            offset_x: 0,
            offset_y: 0,
        })
    }
    fn record(&mut self, mut draw: Draw) -> bool {
        let Some(painter) = self.painter.as_mut() else {
            return false;
        };
        draw.bounds.x = draw.bounds.x.saturating_add(self.offset_x);
        draw.bounds.y = draw.bounds.y.saturating_add(self.offset_y);
        draw.clip = self.clip;
        draw.alpha = (u16::from(draw.alpha) * u16::from(self.opacity) / 255) as u8;
        if draw.alpha != 0
            && draw.bounds.intersection(self.clip).w > 0
            && draw.bounds.intersection(self.clip).h > 0
        {
            painter.push(Command::Draw(draw));
        }
        true
    }
    #[allow(clippy::too_many_arguments)] // Explicit texture geometry and compositing parameters.
    pub fn texture(
        &mut self,
        bounds: Rect,
        image: ImageId,
        source: Rect,
        radius: i32,
        tint: u32,
        strength: u8,
        alpha: u8,
    ) {
        self.record(Draw {
            primitive: Primitive::Image,
            bounds,
            image,
            source,
            top: tint,
            bottom: tint,
            alpha,
            parameters: [radius, i32::from(strength), 0, 0, 0, 0],
            ..Draw::default()
        });
    }
    pub fn layer(&mut self, bounds: Rect, image: ImageId) {
        self.layer_region(bounds, image, Rect::new(0, 0, bounds.w, bounds.h));
    }
    /// GPU-only full-canvas opaque wallpaper. The shared UI supplies the same
    /// blur and darkness bytes as the software compositor's separate passes.
    pub(crate) fn wallpaper_texture(&mut self, blur: u8, darkness: u8) {
        let blur = if self.graphics.minimal_motion() {
            0
        } else {
            blur
        };
        let bounds = Rect::new(0, 0, self.width as i32, self.height as i32);
        self.record(Draw {
            primitive: Primitive::Backdrop,
            bounds,
            source: Rect::new(
                self.wallpaper_offset.x,
                self.wallpaper_offset.y,
                bounds.w,
                bounds.h,
            ),
            image: ImageId::WALLPAPER,
            alpha: 255,
            parameters: [i32::from(blur), i32::from(darkness), 0, 0, 0, 0],
            ..Draw::default()
        });
    }
    /// A crop of a retained, premultiplied layer. Source is independent of the
    /// translated destination, preserving filtering and original coordinates.
    pub fn layer_region(&mut self, bounds: Rect, image: ImageId, source: Rect) {
        self.record(Draw {
            primitive: Primitive::Layer,
            bounds,
            image,
            source,
            alpha: 255,
            ..Draw::default()
        });
    }
    /// Composite one system-owned window. CPU and GPU use the same crop and
    /// rounded bounds; no new framebuffer is allocated during a transition.
    pub fn surface(&mut self, bounds: Rect, source: Backdrop<'_>, crop: Rect, radius: i32) {
        if bounds.w <= 0 || bounds.h <= 0 {
            return;
        }
        if let Backdrop::Texture(id) = source {
            self.texture(bounds, id, crop, radius, 0, 0, 255);
            return;
        }
        let Backdrop::Pixels(pixels) = source else {
            return;
        };
        self.scaled_surface(bounds, pixels, (self.width, self.height), crop, radius);
    }
    /// A bounded retained surface may have a different resolution from its canvas.
    pub(crate) fn scaled_surface(
        &mut self,
        bounds: Rect,
        pixels: &[u32],
        dimensions: (usize, usize),
        crop: Rect,
        radius: i32,
    ) {
        self.resample(bounds, pixels, dimensions, crop, radius);
    }

    pub fn rgba(&mut self, bounds: Rect, bytes: &[u8], image: ImageId) {
        if self.painter.is_some()
            && self.record(Draw {
                primitive: Primitive::Image,
                bounds,
                image,
                source: Rect::new(0, 0, bounds.w, bounds.h),
                alpha: 255,
                ..Draw::default()
            })
        {
            return;
        }
        if bounds.w <= 0
            || bounds.h <= 0
            || bytes.len() != bounds.w as usize * bounds.h as usize * 4
        {
            return;
        }
        for (i, rgba) in bytes.chunks_exact(4).enumerate() {
            let color = u32::from(rgba[0]) << 16 | u32::from(rgba[1]) << 8 | u32::from(rgba[2]);
            self.pixel(
                bounds.x + i as i32 % bounds.w,
                bounds.y + i as i32 / bounds.w,
                color,
                rgba[3],
            );
        }
    }

    /// Bounded, pixel-centred scaling of immutable straight-alpha artwork.
    /// The GPU keeps the same logical source rectangle; the CPU clips before
    /// sampling and uses the common separable Q8 RGB interpolation. Scratch
    /// contains only 256 public axis entries, never an intermediate bitmap.
    pub fn rgba_scaled(
        &mut self,
        bounds: Rect,
        bytes: &[u8],
        dimensions: (usize, usize),
        image: ImageId,
    ) {
        self.rgba_scaled_asset(bounds, bytes, dimensions, dimensions, image);
    }

    /// Public artwork can supply a denser CPU raster while the existing GPU
    /// texture retains its logical dimensions. Both spaces are independently
    /// bounded; density never changes drawing bounds or requires a new surface.
    pub(crate) fn rgba_scaled_asset(
        &mut self,
        bounds: Rect,
        bytes: &[u8],
        pixel_dimensions: (usize, usize),
        logical_dimensions: (usize, usize),
        image: ImageId,
    ) {
        let (width, height) = pixel_dimensions;
        let (logical_width, logical_height) = logical_dimensions;
        if self.opacity == 0
            || !(1..=256).contains(&bounds.w)
            || !(1..=256).contains(&bounds.h)
            || !(1..=256).contains(&width)
            || !(1..=256).contains(&height)
            || !(1..=256).contains(&logical_width)
            || !(1..=256).contains(&logical_height)
            || bytes.len() != width * height * 4
        {
            return;
        }
        if self.painter.is_some()
            && self.record(Draw {
                primitive: Primitive::Image,
                bounds,
                image,
                source: Rect::new(0, 0, logical_width as i32, logical_height as i32),
                alpha: 255,
                ..Draw::default()
            })
        {
            return;
        }
        let left = i64::from(bounds.x) + i64::from(self.offset_x);
        let top = i64::from(bounds.y) + i64::from(self.offset_y);
        let (cx, cy, cr, cb) = self.clip_edges();
        let x0 = left.clamp(cx, cr) as usize;
        let x1 = (left + i64::from(bounds.w)).clamp(cx, cr) as usize;
        let y0 = top.clamp(cy, cb) as usize;
        let y1 = (top + i64::from(bounds.h)).clamp(cy, cb) as usize;
        if x0 == x1 || y0 == y1 {
            return;
        }
        if bounds.w as usize == width && bounds.h as usize == height {
            let source_x = (x0 as i64 - left) as usize;
            let count = x1 - x0;
            for y in y0..y1 {
                let source_y = (y as i64 - top) as usize;
                let at = (source_y * width + source_x) * 4;
                let output = &mut self.pixels[y * self.width + x0..y * self.width + x1];
                for (pixel, rgba) in output
                    .iter_mut()
                    .zip(bytes[at..at + count * 4].chunks_exact(4))
                {
                    let color =
                        u32::from(rgba[0]) << 16 | u32::from(rgba[1]) << 8 | u32::from(rgba[2]);
                    let alpha = (u16::from(rgba[3]) * u16::from(self.opacity) / 255) as u8;
                    *pixel = blend(*pixel, color, alpha);
                }
            }
            return;
        }
        let axis = |position: i64, extent: i32, side: usize| {
            let q = ((position * 2 + 1) * side as i64 * 128 / i64::from(extent) - 128)
                .clamp(0, (side as i64 - 1) * 256);
            let first = q as usize / 256;
            (
                first as u16,
                (first + 1).min(side - 1) as u16,
                (q % 256) as u8,
            )
        };
        let mut horizontal = [(0u16, 0u16, 0u8); 256];
        for (x, sample) in (x0..x1).zip(horizontal.iter_mut()) {
            *sample = axis(x as i64 - left, bounds.w, width);
        }
        let pixel = |x: u16, y: u16| {
            let at = (usize::from(y) * width + usize::from(x)) * 4;
            (
                u32::from(bytes[at]) << 16
                    | u32::from(bytes[at + 1]) << 8
                    | u32::from(bytes[at + 2]),
                u32::from(bytes[at + 3]),
            )
        };
        for y in y0..y1 {
            let (upper, lower, fy) = axis(y as i64 - top, bounds.h, height);
            for (x, &(first, second, fx)) in (x0..x1).zip(&horizontal) {
                let (a, aa) = pixel(first, upper);
                let (b, ba) = pixel(second, upper);
                let (c, ca) = pixel(first, lower);
                let (d, da) = pixel(second, lower);
                let color = gen_graphics::cpu::bilinear_rgb(a, b, c, d, fx, fy);
                let alpha = gen_graphics::cpu::bilinear_rgb(aa, ba, ca, da, fx, fy)
                    * u32::from(self.opacity)
                    / 255;
                let output = &mut self.pixels[y * self.width + x];
                *output = blend(*output, color, alpha as u8);
            }
        }
    }

    pub fn new(pixels: &'a mut [u32], width: usize, height: usize) -> Option<Self> {
        let len = width.checked_mul(height)?;
        if width == 0 || height == 0 || width > 4096 || height > 4096 || pixels.len() < len {
            return None;
        }
        Some(Self {
            painter: None,
            kernel: &Portable,
            optical: None,
            material_backdrop: None,
            glass_style: gen_desktop::appearance::GlassStyle::DEFAULT,
            wallpaper_offset: gen_graphics::wallpaper::Offset { x: 0, y: 0 },
            transient_geometry: false,
            graphics: gen_system::graphics::Mode::Maximum,
            pixels: &mut pixels[..len],
            width,
            height,
            clip: Rect::new(0, 0, width as i32, height as i32),
            opacity: 255,
            offset_y: 0,
            offset_x: 0,
        })
    }
    pub fn with_cpu_kernel(mut self, kernel: &'a dyn Kernel) -> Self {
        self.kernel = kernel;
        self
    }
    pub fn with_optical_cache(mut self, cache: &'a OpticalCache<'_>) -> Self {
        self.optical = Some(cache);
        self
    }
    pub fn with_graphics_mode(mut self, mode: gen_system::graphics::Mode) -> Self {
        self.graphics = mode;
        self
    }
    pub fn with_material_backdrop(mut self, backdrop: MaterialBackdrop<'a>) -> Self {
        self.material_backdrop = Some(backdrop);
        self
    }
    pub fn set_material_backdrop(&mut self, backdrop: Option<MaterialBackdrop<'a>>) {
        self.material_backdrop = backdrop;
    }
    /// Animated geometry may reuse an exact cached plan, but cannot replace
    /// settled plans with intermediate radii. Misses use the exact direct path.
    pub fn with_material_options(mut self, refraction: u8, transient_geometry: bool) -> Self {
        self.set_material_options(refraction, transient_geometry);
        self
    }
    pub fn set_material_options(&mut self, refraction: u8, transient_geometry: bool) {
        self.glass_style = self.glass_style.with_refraction(refraction);
        self.transient_geometry = transient_geometry;
    }
    pub fn with_visual(
        mut self,
        visual: gen_desktop::appearance::Visual,
        offset: gen_graphics::wallpaper::Offset,
    ) -> Self {
        self.set_visual(visual, offset);
        self
    }
    pub(crate) fn set_visual(
        &mut self,
        visual: gen_desktop::appearance::Visual,
        offset: gen_graphics::wallpaper::Offset,
    ) {
        self.glass_style = visual.glass;
        self.wallpaper_offset = offset.bounded();
    }
    pub(crate) fn glass_style(&self) -> gen_desktop::appearance::GlassStyle {
        self.glass_style
    }
    pub(crate) fn material_glass(
        &self,
        strength: u8,
        tint: u32,
        alpha: u8,
        roughness: u8,
    ) -> gen_graphics::glass::Glass {
        let strength = if self.graphics.optics() { strength } else { 0 };
        gen_graphics::glass::Glass::new(
            strength,
            self.glass_style.color(tint),
            self.glass_style.opacity(alpha),
        )
        .with_concentration(self.glass_style.concentration())
        .with_roughness(roughness)
        .with_surface_reflection()
    }
    pub(crate) fn public_backdrop(&self) -> Option<MaterialBackdrop<'a>> {
        self.material_backdrop
            .filter(|pair| pair.class == BackdropClass::Wallpaper)
    }
    fn sampling_offset(&self, source: Backdrop<'_>) -> gen_graphics::wallpaper::Offset {
        let public = match source {
            Backdrop::Texture(id) => matches!(id, ImageId::WALLPAPER | ImageId::FROST),
            Backdrop::Pixels(_) => self.public_backdrop().is_some_and(|pair| {
                source.same_source(pair.sharp) || source.same_source(pair.filtered)
            }),
        };
        if public {
            self.wallpaper_offset
        } else {
            gen_graphics::wallpaper::Offset::default()
        }
    }
    pub(crate) fn material_refraction(&self) -> u8 {
        self.glass_style.refraction()
    }
    pub fn graphics_mode(&self) -> gen_system::graphics::Mode {
        self.graphics
    }
    pub fn clear(&mut self, color: u32) {
        if self.painter.is_some()
            && self.record(Draw {
                bounds: Rect::new(0, 0, self.width as i32, self.height as i32),
                top: color,
                bottom: color,
                alpha: 255,
                ..Draw::default()
            })
        {
            return;
        }
        let (left, top, right, bottom) = self.clip_edges();
        for y in top as usize..bottom as usize {
            self.pixels[y * self.width + left as usize..y * self.width + right as usize]
                .fill(color);
        }
    }
    pub fn copy<'b>(&mut self, source: impl Into<Backdrop<'b>>) {
        let source = source.into();
        let shift = self.sampling_offset(source);
        let source = match source {
            Backdrop::Pixels(p) => p,
            Backdrop::Texture(id) => {
                self.texture(
                    Rect::new(0, 0, self.width as i32, self.height as i32),
                    id,
                    Rect::new(shift.x, shift.y, self.width as i32, self.height as i32),
                    0,
                    0,
                    0,
                    255,
                );
                return;
            }
        };
        let source = &source[..self.width * self.height];
        if shift != gen_graphics::wallpaper::Offset::default() {
            self.wallpaper_rows(source, source, 0, 0, shift);
            return;
        }
        if self.clip == Rect::new(0, 0, self.width as i32, self.height as i32) {
            self.pixels.copy_from_slice(source);
        } else {
            let (left, top, right, bottom) = self.clip_edges();
            for y in top as usize..bottom as usize {
                let range = y * self.width + left as usize..y * self.width + right as usize;
                self.pixels[range.clone()].copy_from_slice(&source[range]);
            }
        }
    }
    pub(crate) fn wallpaper(&mut self, sharp: &[u32], frost: Backdrop<'_>, blur: u8, darkness: u8) {
        let Backdrop::Pixels(frost) = frost else {
            return;
        };
        if sharp.len() < self.width * self.height || frost.len() < self.width * self.height {
            return;
        }
        if self.opacity != 255 || self.offset_x != 0 || self.offset_y != 0 {
            self.copy(sharp);
            self.backdrop(frost, 0, blur);
            self.round_rect(
                Rect::new(0, 0, self.width as i32, self.height as i32),
                0,
                0,
                darkness,
            );
            return;
        }
        let shift = self.sampling_offset(Backdrop::Pixels(sharp));
        if shift != gen_graphics::wallpaper::Offset::default() {
            self.wallpaper_rows(sharp, frost, blur, darkness, shift);
            return;
        }
        let (left, top, right, bottom) = self.clip_edges();
        for y in top as usize..bottom as usize {
            let r = y * self.width + left as usize..y * self.width + right as usize;
            wallpaper_span(
                self.kernel,
                &mut self.pixels[r.clone()],
                &sharp[r.clone()],
                &frost[r],
                blur,
                darkness,
            );
        }
    }
    /// Clip in screen coordinates, independently of drawing offsets. Empty or
    /// extreme rectangles stay bounded; every raster primitive uses this clip.
    pub fn set_clip(&mut self, rect: Rect) {
        let x = i64::from(rect.x).clamp(0, self.width as i64);
        let y = i64::from(rect.y).clamp(0, self.height as i64);
        let right = (i64::from(rect.x) + i64::from(rect.w.max(0))).clamp(x, self.width as i64);
        let bottom = (i64::from(rect.y) + i64::from(rect.h.max(0))).clamp(y, self.height as i64);
        self.clip = Rect::new(x as i32, y as i32, (right - x) as i32, (bottom - y) as i32);
    }
    pub fn clip(&self) -> Rect {
        self.clip
    }
    /// Intersect a local content box with its parent's physical clip.
    pub fn clip_content(&mut self, rect: Rect) {
        let x = rect.x.saturating_add(self.offset_x).max(self.clip.x);
        let y = rect.y.saturating_add(self.offset_y).max(self.clip.y);
        let right = rect
            .x
            .saturating_add(self.offset_x)
            .saturating_add(rect.w)
            .min(self.clip.x.saturating_add(self.clip.w));
        let bottom = rect
            .y
            .saturating_add(self.offset_y)
            .saturating_add(rect.h)
            .min(self.clip.y.saturating_add(self.clip.h));
        self.set_clip(Rect::new(
            x,
            y,
            right.saturating_sub(x).max(0),
            bottom.saturating_sub(y).max(0),
        ));
    }
    pub fn reset_clip(&mut self) {
        self.clip = Rect::new(0, 0, self.width as i32, self.height as i32);
    }
    fn clip_edges(&self) -> (i64, i64, i64, i64) {
        (
            i64::from(self.clip.x),
            i64::from(self.clip.y),
            i64::from(self.clip.x + self.clip.w),
            i64::from(self.clip.y + self.clip.h),
        )
    }
    pub fn pixels(&self) -> &[u32] {
        self.pixels
    }
    pub fn pixel(&mut self, x: i32, y: i32, color: u32, alpha: u8) {
        if self.painter.is_some()
            && self.record(Draw {
                bounds: Rect::new(x, y, 1, 1),
                top: color,
                bottom: color,
                alpha,
                ..Draw::default()
            })
        {
            return;
        }
        let x = i64::from(x) + i64::from(self.offset_x);
        let y = i64::from(y) + i64::from(self.offset_y);
        let (left, top, right, bottom) = self.clip_edges();
        if x < left || x >= right || y < top || y >= bottom {
            return;
        }
        let index = y as usize * self.width + x as usize;
        let alpha = (u16::from(alpha) * u16::from(self.opacity) / 255) as u8;
        self.pixels[index] = blend(self.pixels[index], color, alpha);
    }
    pub fn rect(&mut self, x: i32, y: i32, width: u32, height: u32, color: u32) {
        if self.painter.is_some()
            && self.record(Draw {
                bounds: Rect::new(
                    x,
                    y,
                    width.min(i32::MAX as u32) as i32,
                    height.min(i32::MAX as u32) as i32,
                ),
                top: color,
                bottom: color,
                alpha: 255,
                ..Draw::default()
            })
        {
            return;
        }
        let (left, top, right, bottom) = self.clip_edges();
        let x0 = (i64::from(x) + i64::from(self.offset_x)).clamp(left, right) as usize;
        let y0 = (i64::from(y) + i64::from(self.offset_y)).clamp(top, bottom) as usize;
        let x1 = (i64::from(x) + i64::from(self.offset_x) + i64::from(width)).clamp(left, right)
            as usize;
        let y1 = (i64::from(y) + i64::from(self.offset_y) + i64::from(height)).clamp(top, bottom)
            as usize;
        for row in y0..y1 {
            blend_span(
                self.kernel,
                &mut self.pixels[row * self.width + x0..row * self.width + x1],
                color,
                self.opacity,
            );
        }
    }
    fn rounded(&mut self, r: Rect, radius: i32, sample: impl FnMut(usize, usize) -> (u32, u8)) {
        self.rounded_impl(r, radius, sample, false, None);
    }
    fn rounded_impl(
        &mut self,
        r: Rect,
        radius: i32,
        mut sample: impl FnMut(usize, usize) -> (u32, u8),
        uniform_row: bool,
        source: Option<SourceRow<'_>>,
    ) {
        if self.opacity == 0 {
            return;
        }
        for row in rounded::Rows::new(r, radius, (self.offset_x, self.offset_y), self.clip) {
            let (y, left, right, x0, x1) = (row.y, row.left, row.right, row.x0, row.x1);
            let span = &mut self.pixels[y * self.width + x0..y * self.width + x1];
            if (uniform_row || source.is_some()) && !span.is_empty() {
                let (color, alpha) = sample(x0, y);
                let whole = row.whole();
                let first = whole.start - x0;
                let end = whole.end - x0;
                let opacity = (u16::from(alpha) * u16::from(self.opacity) / 255) as u8;
                if let Some(source) = source {
                    surface_span(
                        self.kernel,
                        &mut span[first..end],
                        &source.pixels[y * self.width + x0 + first..y * self.width + x0 + end],
                        source.tint,
                        source.alpha,
                        self.opacity,
                    );
                } else {
                    blend_span(self.kernel, &mut span[first..end], color, opacity);
                }
                for range in [0..first, end..span.len()] {
                    for (i, pixel) in span[range.clone()].iter_mut().enumerate() {
                        let x = x0 + range.start + i;
                        let (color, alpha) = if source.is_some() {
                            sample(x, y)
                        } else {
                            (color, alpha)
                        };
                        let coverage = ((x as i64 * 256 + 256).min(right)
                            - (x as i64 * 256).max(left))
                        .clamp(0, 256) as u32;
                        let a = (u32::from(alpha) * coverage * u32::from(self.opacity)
                            / (256 * 255)) as u8;
                        *pixel = blend(*pixel, color, a);
                    }
                }
                continue;
            }
            if left.rem_euclid(256) == 0 && right.rem_euclid(256) == 0 {
                // Straight scanlines cover whole pixels: no corner coverage
                // arithmetic or framebuffer bounds checks for every pixel.
                for (index, pixel) in span.iter_mut().enumerate() {
                    let (color, alpha) = sample(x0 + index, y);
                    let a = (u16::from(alpha) * u16::from(self.opacity) / 255) as u8;
                    *pixel = blend(*pixel, color, a);
                }
                continue;
            }
            for (index, pixel) in span.iter_mut().enumerate() {
                let x = x0 + index;
                let coverage = ((x as i64 * 256 + 256).min(right) - (x as i64 * 256).max(left))
                    .clamp(0, 256) as u32;
                let (color, alpha) = sample(x, y);
                let a = (u32::from(alpha) * coverage * u32::from(self.opacity) / (256 * 255)) as u8;
                *pixel = blend(*pixel, color, a);
            }
        }
    }
    pub fn round_rect(&mut self, r: Rect, radius: i32, color: u32, alpha: u8) {
        if self.painter.is_some()
            && self.record(Draw {
                bounds: r,
                top: color,
                bottom: color,
                alpha,
                parameters: [radius, 0, 0, 0, 0, 0],
                ..Draw::default()
            })
        {
            return;
        }
        self.rounded_impl(r, radius, |_, _| (color, alpha), true, None);
    }
    /// Vertical material gradient, sampled relative to the translated shape.
    pub fn gradient(&mut self, r: Rect, radius: i32, top: u32, bottom: u32, alpha: u8) {
        if !self.graphics.gradients() {
            self.round_rect(r, radius, blend(top, bottom, 127), alpha);
            return;
        }
        if self.painter.is_some()
            && self.record(Draw {
                bounds: r,
                top,
                bottom,
                alpha,
                parameters: [radius, 0, 0, 0, 0, 0],
                ..Draw::default()
            })
        {
            return;
        }
        let origin = i64::from(r.y) + i64::from(self.offset_y);
        let height = i64::from(r.h.saturating_sub(1).max(1));
        self.rounded_impl(
            r,
            radius,
            |_, y| {
                let t = ((y as i64 - origin) * 255 / height).clamp(0, 255) as u8;
                (blend(top, bottom, t), alpha)
            },
            true,
            None,
        );
    }
    /// Composite a cached, filtered image inside the current clip. Foreground
    /// content is painted afterwards and never goes through this filter.
    pub fn backdrop<'b>(&mut self, source: impl Into<Backdrop<'b>>, darkness: u8, mix: u8) {
        let source = source.into();
        let shift = self.sampling_offset(source);
        let source = match source {
            Backdrop::Pixels(p) => p,
            Backdrop::Texture(id) => {
                self.texture(
                    Rect::new(0, 0, self.width as i32, self.height as i32),
                    id,
                    Rect::new(shift.x, shift.y, self.width as i32, self.height as i32),
                    0,
                    0,
                    darkness,
                    mix,
                );
                return;
            }
        };
        if source.len() < self.width * self.height {
            return;
        }
        let alpha = (u16::from(mix) * u16::from(self.opacity) / 255) as u8;
        if alpha == 0 {
            return;
        }
        if shift != gen_graphics::wallpaper::Offset::default() {
            self.shifted_backdrop_rows(source, darkness, alpha, shift);
            return;
        }
        let (left, top, right, bottom) = self.clip_edges();
        let x0 = i64::from(self.offset_x).clamp(left, right) as usize;
        let x1 = (i64::from(self.offset_x) + self.width as i64).clamp(left, right) as usize;
        let y0 = i64::from(self.offset_y).clamp(top, bottom) as usize;
        let y1 = (i64::from(self.offset_y) + self.height as i64).clamp(top, bottom) as usize;
        for y in y0..y1 {
            let input = &source[y * self.width + x0..y * self.width + x1];
            let output = &mut self.pixels[y * self.width + x0..y * self.width + x1];
            let n = self.kernel.backdrop(output, input, darkness, alpha);
            let n = if n <= output.len() { n } else { 0 };
            for (p, s) in output[n..].iter_mut().zip(&input[n..]) {
                *p = blend(*p, blend(*s, 0, darkness), alpha);
            }
        }
    }
    /// Sample a compositor-owned filtered surface. One draw, no filtering or
    /// allocation per component; both backends sample in screen coordinates.
    pub(crate) fn frosted_surface(
        &mut self,
        r: Rect,
        radius: i32,
        backdrop: Backdrop<'_>,
        tint: u32,
        opacity: u8,
    ) {
        match backdrop {
            Backdrop::Texture(image) => self.texture(
                r,
                image,
                Rect::new(r.x + self.offset_x, r.y + self.offset_y, r.w, r.h),
                radius,
                tint,
                opacity,
                255,
            ),
            Backdrop::Pixels(pixels) => {
                let width = self.width;
                if pixels.len() < width * self.height {
                    return;
                }
                self.rounded_impl(
                    r,
                    radius,
                    |x, y| (blend(pixels[y * width + x], tint, opacity), 255),
                    false,
                    Some(SourceRow {
                        pixels,
                        tint,
                        alpha: opacity,
                    }),
                );
            }
        }
    }
    pub fn glass<'b>(
        &mut self,
        r: Rect,
        radius: i32,
        backdrop: impl Into<Backdrop<'b>>,
        tint: u32,
        strength: u8,
    ) {
        let backdrop = match backdrop.into() {
            Backdrop::Pixels(p) => p,
            Backdrop::Texture(id) => {
                self.round_rect(
                    Rect::new(
                        r.x.saturating_sub(2),
                        r.y.saturating_add(5),
                        r.w.saturating_add(4),
                        r.h.saturating_add(4),
                    ),
                    radius + 3,
                    0x030711,
                    35,
                );
                self.round_rect(r, radius, 0xdceaff, 40);
                let inner = r.inset(1);
                self.texture(
                    inner,
                    id,
                    Rect::new(
                        inner.x + self.offset_x,
                        inner.y + self.offset_y,
                        inner.w,
                        inner.h,
                    ),
                    radius - 1,
                    tint,
                    strength,
                    255,
                );
                self.round_rect(
                    Rect::new(r.x + radius, r.y, r.w - radius * 2, 1),
                    0,
                    0xffffff,
                    35,
                );
                return;
            }
        };
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        let radius = radius.clamp(0, 4096);
        let width = self.width;
        if backdrop.len() < self.width * self.height {
            return;
        }
        // Soft cast shadow and a narrow highlight frame; no blur per component.
        self.round_rect(
            Rect::new(
                r.x.saturating_sub(2),
                r.y.saturating_add(5),
                r.w.saturating_add(4),
                r.h.saturating_add(4),
            ),
            radius + 3,
            0x030711,
            35,
        );
        self.round_rect(r, radius, 0xdceaff, 40);
        self.rounded(r.inset(1), radius - 1, |x, y| {
            (blend(backdrop[y * width + x], tint, strength), 255)
        });
        self.round_rect(
            Rect::new(
                r.x.saturating_add(radius),
                r.y,
                r.w.saturating_sub(radius * 2),
                1,
            ),
            0,
            0xffffff,
            35,
        );
    }
    pub fn circle(&mut self, x: i32, y: i32, r: i32, color: u32, alpha: u8) {
        if !(1..=4096).contains(&r) {
            return;
        }
        self.round_rect(
            Rect::new(x.saturating_sub(r), y.saturating_sub(r), r * 2, r * 2),
            r,
            color,
            alpha,
        );
    }
    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: u32, alpha: u8) {
        if self.painter.is_some() {
            self.stroke_line(
                (x0.saturating_mul(256), y0.saturating_mul(256)),
                (x1.saturating_mul(256), y1.saturating_mul(256)),
                384,
                color,
                alpha,
            );
            return;
        }
        // UI paths are bounded to a viewport before interpolation; pathological
        // external coordinates must never turn into an unbounded loop.
        if [x0, y0, x1, y1].iter().any(|v| !(-8192..=8192).contains(v)) {
            return;
        }
        let dx = x1 - x0;
        let dy = y1 - y0;
        let steps = dx.abs().max(dy.abs()).max(1);
        for n in 0..=steps {
            let x = (i64::from(x0) * 256 + i64::from(dx) * i64::from(n) * 256 / i64::from(steps))
                as i32;
            let y = (i64::from(y0) * 256 + i64::from(dy) * i64::from(n) * 256 / i64::from(steps))
                as i32;
            let ix = x.div_euclid(256);
            let iy = y.div_euclid(256);
            let fx = x.rem_euclid(256);
            let fy = y.rem_euclid(256);
            for (px, py, w) in [
                (ix, iy, (256 - fx) * (256 - fy)),
                (ix + 1, iy, fx * (256 - fy)),
                (ix, iy + 1, (256 - fx) * fy),
                (ix + 1, iy + 1, fx * fy),
            ] {
                self.pixel(px, py, color, (u32::from(alpha) * w as u32 / 65536) as u8);
                self.pixel(
                    px,
                    py + 1,
                    color,
                    (u32::from(alpha) * w as u32 / 65536) as u8,
                );
            }
        }
    }
    /// Align related labels on a shared baseline, independently of line height.
    pub fn text_baseline(&mut self, x: i32, baseline: i32, text: &str, font: Font, color: u32) {
        self.text(x, baseline.saturating_sub(font.ascent()), text, font, color);
    }
    pub fn centered(&mut self, r: Rect, text: &str, font: Font, color: u32) {
        self.text(
            r.x.saturating_add(r.w.saturating_sub(typography::width(text, font)) / 2),
            r.y.saturating_add(r.h.saturating_sub(font.height()) / 2),
            text,
            font,
            color,
        );
    }
}

#[cfg(test)]
mod rgba_scaling_tests {
    use super::*;

    #[test]
    fn identity_scaling_matches_existing_rgba_pixels_with_clip_and_opacity() {
        let mut bytes = [0u8; 9 * 7 * 4];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = (i % 256) as u8;
        }
        for opacity in [0, 1, 127, 254, 255] {
            let mut expected = [0x8a123456; 24 * 20 + 8];
            let mut actual = expected;
            for (output, scaled) in [(&mut expected, false), (&mut actual, true)] {
                let mut c = Canvas::new(output, 24, 20).unwrap();
                c.set_clip(Rect::new(4, 6, 8, 8));
                c.opacity = opacity;
                c.offset_x = -2;
                c.offset_y = 3;
                let r = Rect::new(4, 2, 9, 7);
                if scaled {
                    c.rgba_scaled(r, &bytes, (9, 7), ImageId::LOGO);
                } else {
                    c.rgba(r, &bytes, ImageId::LOGO);
                }
            }
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn scaling_clips_extreme_offsets_and_preserves_gpu_source_coordinates() {
        let bytes = [255u8; 28 * 28 * 4];
        let mut actual = [0x123456; 80 * 80 + 8];
        let mut expected = actual;
        for (output, x, offset) in [(&mut actual, i32::MAX, i32::MIN), (&mut expected, -1, 0)] {
            let mut c = Canvas::new(output, 80, 80).unwrap();
            c.offset_x = offset;
            c.set_clip(Rect::new(7, 9, 70, 70));
            c.rgba_scaled(Rect::new(x, 4, 64, 64), &bytes, (28, 28), ImageId::LOGO);
        }
        assert_eq!(actual, expected);
        assert_eq!(&actual[80 * 80..], &[0x123456; 8]);

        let mut commands = [Command::EMPTY; 2];
        let mut frame = gen_graphics::SceneFrame::new(&mut commands, 1);
        let mut c = Canvas::recording(&mut frame, 480, 800).unwrap();
        c.opacity = 127;
        c.rgba_scaled(Rect::new(208, 32, 64, 64), &bytes, (28, 28), ImageId::LOGO);
        c.rgba_scaled(Rect::new(0, 0, 257, 64), &bytes, (28, 28), ImageId::LOGO);
        c.rgba_scaled(
            Rect::new(0, 0, 64, 64),
            &bytes[..1],
            (28, 28),
            ImageId::LOGO,
        );
        let draws = frame.commands().unwrap();
        assert_eq!(draws.len(), 1);
        let Command::Draw(draw) = draws[0] else {
            panic!("expected image draw")
        };
        assert_eq!(draw.bounds, Rect::new(208, 32, 64, 64));
        assert_eq!(draw.source, Rect::new(0, 0, 28, 28));
        assert_eq!(draw.alpha, 127);
    }

    #[test]
    fn dense_rgba_matches_scalar_interpolation_with_clipping_and_opacity() {
        let (_, bytes) = crate::gpu_assets::logo(3, 1);
        for (bounds, offset) in [
            (Rect::new(-5, -3, 64, 64), (1, 2)),
            (Rect::new(12, 10, 37, 61), (0, 0)),
            (Rect::new(i32::MAX, 4, 64, 64), (i32::MIN, 0)),
        ] {
            for opacity in [0, 1, 127, 254, 255] {
                let mut actual = [0x8a123456; 80 * 80 + 8];
                let mut expected = actual;
                let clip = Rect::new(7, 9, 43, 41);
                let mut c = Canvas::new(&mut actual, 80, 80).unwrap();
                c.opacity = opacity;
                c.offset_x = offset.0;
                c.offset_y = offset.1;
                c.set_clip(clip);
                c.rgba_scaled_asset(bounds, bytes, (84, 84), (28, 28), ImageId::LOGO);
                let left = i64::from(bounds.x) + i64::from(offset.0);
                let top = i64::from(bounds.y) + i64::from(offset.1);
                let rgba = |x, y| {
                    let at = (y * 84 + x) * 4;
                    (
                        u32::from(bytes[at]) << 16
                            | u32::from(bytes[at + 1]) << 8
                            | u32::from(bytes[at + 2]),
                        u32::from(bytes[at + 3]),
                    )
                };
                for y in clip.y..clip.y + clip.h {
                    for x in clip.x..clip.x + clip.w {
                        let dx = i64::from(x) - left;
                        let dy = i64::from(y) - top;
                        if !(0..i64::from(bounds.w)).contains(&dx)
                            || !(0..i64::from(bounds.h)).contains(&dy)
                        {
                            continue;
                        }
                        let sx = ((2 * dx + 1) * 84 * 128 / i64::from(bounds.w) - 128)
                            .clamp(0, 83 * 256);
                        let sy = ((2 * dy + 1) * 84 * 128 / i64::from(bounds.h) - 128)
                            .clamp(0, 83 * 256);
                        let (x0, y0) = (sx as usize / 256, sy as usize / 256);
                        let (x1, y1) = ((x0 + 1).min(83), (y0 + 1).min(83));
                        let (fx, fy) = ((sx % 256) as u8, (sy % 256) as u8);
                        let (a, aa) = rgba(x0, y0);
                        let (b, ba) = rgba(x1, y0);
                        let (c, ca) = rgba(x0, y1);
                        let (d, da) = rgba(x1, y1);
                        let color = blend(blend(a, b, fx), blend(c, d, fx), fy);
                        let alpha = blend(blend(aa, ba, fx), blend(ca, da, fx), fy)
                            * u32::from(opacity)
                            / 255;
                        let at = y as usize * 80 + x as usize;
                        expected[at] = blend(expected[at], color, alpha as u8);
                    }
                }
                assert_eq!(actual, expected, "{bounds:?} opacity={opacity}");
            }
        }
    }

    #[test]
    fn dense_rgba_rejects_invalid_logical_extents_before_gpu_recording() {
        let (_, bytes) = crate::gpu_assets::logo(3, 1);
        let mut commands = [Command::EMPTY; 1];
        let mut frame = gen_graphics::SceneFrame::new(&mut commands, 1);
        {
            let mut c = Canvas::recording(&mut frame, 480, 800).unwrap();
            let bounds = Rect::new(208, 32, 64, 64);
            for logical in [(0, 28), (28, 0), (257, 28), (28, usize::MAX)] {
                c.rgba_scaled_asset(bounds, bytes, (84, 84), logical, ImageId::LOGO);
            }
            c.rgba_scaled_asset(bounds, &bytes[..1], (84, 84), (28, 28), ImageId::LOGO);
        }
        assert!(frame.commands().unwrap().is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn batched_frost_preserves_varying_edge_samples_clipping_and_coverage() {
        let source: alloc::vec::Vec<u32> = (0..64 * 64)
            .map(|i| (i as u32).wrapping_mul(374761393) & 0xffffff)
            .collect();
        for (bounds, radius, offset) in [
            (Rect::new(3, 4, 41, 37), 18, (0, 0)),
            (Rect::new(-7, -5, 58, 49), 23, (4, 2)),
            (Rect::new(19, 30, 50, 46), 19, (-6, -8)),
            (Rect::new(0, 0, 64, 64), 0, (0, 0)),
        ] {
            for alpha in [0, 1, 128, 254, 255] {
                for tint_alpha in [0, 1, 128, 254, 255] {
                    let mut actual = source.clone();
                    let mut expected = source.clone();
                    for (output, batched) in [(&mut actual, true), (&mut expected, false)] {
                        let mut c = Canvas::new(output, 64, 64).unwrap();
                        c.offset_x = offset.0;
                        c.offset_y = offset.1;
                        c.opacity = alpha;
                        c.clip_content(Rect::new(2, 1, 59, 60));
                        if batched {
                            c.frosted_surface(
                                bounds,
                                radius,
                                (&source[..]).into(),
                                0xa37e51,
                                tint_alpha,
                            );
                        } else {
                            c.rounded(bounds, radius, |x, y| {
                                (blend(source[y * 64 + x], 0xa37e51, tint_alpha), 255)
                            });
                        }
                    }
                    assert_eq!(
                        actual, expected,
                        "{bounds:?} radius={radius} alpha={alpha} tint={tint_alpha}"
                    );
                }
            }
        }
    }
}
