//! Optional exact CPU row kernels. No ISA, MMIO or user-provided pointer lives
//! in the graphics contract; a kernel returns the prefix it has processed.
pub mod sampling;

pub trait Kernel {
    /// Gather and interpolate a validated horizontal plan, producing RGB.
    fn sample(&self, _pixels: &mut [u32], _source: &[u32], _plan: &sampling::Plan<'_>) -> usize {
        0
    }
    /// Filter two rows, narrow to RGB, then composite over the destination.
    /// Implementations must preserve both Q8 rounding stages independently.
    fn mix_surface(
        &self,
        _pixels: &mut [u32],
        _a: &[u32],
        _b: &[u32],
        _mix: u8,
        _alpha: u8,
    ) -> usize {
        0
    }
    fn wallpaper(
        &self,
        _pixels: &mut [u32],
        _sharp: &[u32],
        _frost: &[u32],
        _blur: u8,
        _darkness: u8,
    ) -> usize {
        0
    }
    fn surface(
        &self,
        _pixels: &mut [u32],
        _source: &[u32],
        _tint: u32,
        _tint_alpha: u8,
        _alpha: u8,
    ) -> usize {
        0
    }
    fn blend_color(&self, _pixels: &mut [u32], _color: u32, _alpha: u8) -> usize {
        0
    }
    fn backdrop(&self, _pixels: &mut [u32], _source: &[u32], _darkness: u8, _alpha: u8) -> usize {
        0
    }
}
pub struct Portable;
impl Kernel for Portable {}

/// Exact separable Q8 interpolation for RGB source samples. Keep the two
/// narrowing stages; source high bytes are not transparency. Constant weights
/// are shared by both horizontal pairs instead of rebuilding three blends.
#[inline]
pub fn bilinear_rgb(a: u32, b: u32, c: u32, d: u32, x: u8, y: u8) -> u32 {
    if x == 0 {
        return if y == 0 {
            a & 0xffffff
        } else {
            Weights::new(y).apply(a, c)
        };
    }
    let horizontal = Weights::new(x);
    if y == 0 {
        return horizontal.apply(a, b);
    }
    if y == 255 {
        return horizontal.apply(c, d);
    }
    Weights::new(y).apply(horizontal.apply(a, b), horizontal.apply(c, d))
}

/// Filter and composite without an intermediate image/row. Fully opaque
/// spans write the interpolation directly; fading spans retain the exact
/// two-stage rounding, including the high byte at both blend endpoints.
pub fn mix_surface_span(
    kernel: &dyn Kernel,
    pixels: &mut [u32],
    a: &[u32],
    b: &[u32],
    mix: u8,
    alpha: u8,
) {
    if alpha == 0 || a.len() < pixels.len() || b.len() < pixels.len() {
        return;
    }
    if mix == 0 || mix == 255 {
        surface_span(kernel, pixels, if mix == 0 { a } else { b }, 0, 0, alpha);
        return;
    }
    if alpha == 255 {
        mix_span(kernel, pixels, a, b, mix);
        return;
    }
    let n = kernel.mix_surface(pixels, a, b, mix, alpha);
    let n = if n <= pixels.len() { n } else { 0 };
    let filter = Weights::new(mix);
    let opacity = Weights::new(alpha);
    for ((p, a), b) in pixels[n..].iter_mut().zip(&a[n..]).zip(&b[n..]) {
        *p = opacity.apply(*p, filter.apply(*a, *b));
    }
}

/// Hoist complementary weights outside fused loops. Raw zero-alpha blends
/// retain their high byte and are handled before this RGB-only helper.
/// Masked channels times weights summing to 256 cannot
/// overflow u32 (at most 0xff00ff00); explicit wrapping arithmetic expresses
/// that bound without per-pixel overflow branches blocking vectorization.
struct Weights {
    foreground: u32,
    background: u32,
}
impl Weights {
    fn new(alpha: u8) -> Self {
        let foreground = u32::from(alpha) + 1;
        Self {
            foreground,
            background: 256 - foreground,
        }
    }
    #[inline]
    fn apply(&self, background: u32, foreground: u32) -> u32 {
        let channels = |mask: u32| {
            ((background & mask)
                .wrapping_mul(self.background)
                .wrapping_add((foreground & mask).wrapping_mul(self.foreground))
                >> 8)
                & mask
        };
        channels(0xff00ff) | channels(0x00ff00)
    }
}

/// Interpolate two readable rows with the UI's Q8 blend (alpha + 1, two
/// explicit endpoints). Also used by the separable image filters. This is
/// intentionally distinct from HAL display scaling's +128 rounded filter.
pub fn mix_span(kernel: &dyn Kernel, out: &mut [u32], a: &[u32], b: &[u32], alpha: u8) {
    if a.len() < out.len() || b.len() < out.len() {
        return;
    }
    if alpha == 0 {
        out.copy_from_slice(&a[..out.len()]);
        return;
    }
    if alpha == 255 {
        surface_span(kernel, out, b, 0, 0, 255);
        return;
    }
    let n = kernel.wallpaper(out, a, b, alpha, 0);
    let n = if n <= out.len() { n } else { 0 };
    let weights = Weights::new(alpha);
    for ((p, a), b) in out[n..].iter_mut().zip(&a[n..]).zip(&b[n..]) {
        *p = weights.apply(*a, *b);
    }
}

/// Opaque backdrop in the original order: sharp -> frost -> dark. Endpoints
/// reuse the one-source row kernel; intermediate mixes narrow before darkening.
pub fn wallpaper_span(
    kernel: &dyn Kernel,
    pixels: &mut [u32],
    sharp: &[u32],
    frost: &[u32],
    blur: u8,
    darkness: u8,
) {
    if sharp.len() < pixels.len() || frost.len() < pixels.len() {
        return;
    }
    if blur == 0 && darkness == 0 {
        pixels.copy_from_slice(&sharp[..pixels.len()]);
        return;
    }
    let n = match blur {
        0 => kernel.backdrop(pixels, sharp, darkness, 255),
        255 => kernel.backdrop(pixels, frost, darkness, 255),
        _ => kernel.wallpaper(pixels, sharp, frost, blur, darkness),
    };
    let n = if n <= pixels.len() { n } else { 0 };
    for ((p, a), b) in pixels[n..].iter_mut().zip(&sharp[n..]).zip(&frost[n..]) {
        *p = blend(blend(*a, *b, blur), 0, darkness);
    }
}

/// Tint a readable source, then composite it over the output, preserving the
/// exact narrowing order of the two blends. No temporary framebuffer needed.
pub fn surface_span(
    kernel: &dyn Kernel,
    pixels: &mut [u32],
    source: &[u32],
    tint: u32,
    tint_alpha: u8,
    alpha: u8,
) {
    if alpha == 0 || source.len() < pixels.len() {
        return;
    }
    if tint_alpha == 255 {
        blend_span(kernel, pixels, tint, alpha);
        return;
    }
    let n = kernel.surface(pixels, source, tint, tint_alpha, alpha);
    let n = if n <= pixels.len() { n } else { 0 };
    for (p, s) in pixels[n..].iter_mut().zip(&source[n..]) {
        *p = blend(*p, blend(*s, tint, tint_alpha), alpha);
    }
}

/// Mix sharp/filtered transmission, apply tint, then coverage, with one exact
/// narrowing per stage. Endpoints retain the accelerated one-source paths.
#[allow(clippy::too_many_arguments)] // Three independent optical/compositing weights.
pub fn material_span(
    kernel: &dyn Kernel,
    pixels: &mut [u32],
    sharp: &[u32],
    filtered: &[u32],
    roughness: u8,
    tint: u32,
    tint_alpha: u8,
    alpha: u8,
) {
    if alpha == 0 || sharp.len() < pixels.len() || filtered.len() < pixels.len() {
        return;
    }
    if tint_alpha == 255 {
        blend_span(kernel, pixels, tint, alpha);
    } else if roughness == 0 || roughness == 255 {
        surface_span(
            kernel,
            pixels,
            if roughness == 0 { sharp } else { filtered },
            tint,
            tint_alpha,
            alpha,
        );
    } else if tint_alpha == 0 {
        mix_surface_span(kernel, pixels, sharp, filtered, roughness, alpha);
    } else if alpha == 255 {
        mix_span(kernel, pixels, sharp, filtered, roughness);
        blend_span(kernel, pixels, tint, tint_alpha);
    } else {
        let mix = Weights::new(roughness);
        let tint_weight = Weights::new(tint_alpha);
        let opacity = Weights::new(alpha);
        for ((p, a), b) in pixels.iter_mut().zip(sharp).zip(filtered) {
            *p = opacity.apply(*p, tint_weight.apply(mix.apply(*a, *b), tint));
        }
    }
}

#[inline]
pub fn blend(background: u32, foreground: u32, alpha: u8) -> u32 {
    if alpha == 255 {
        return foreground & 0xffffff;
    }
    if alpha == 0 {
        return background;
    }
    Weights::new(alpha).apply(background, foreground)
}
pub fn blend_span(kernel: &dyn Kernel, pixels: &mut [u32], color: u32, alpha: u8) {
    if alpha == 0 {
        return;
    }
    if alpha == 255 {
        pixels.fill(color & 0xffffff);
        return;
    }
    let n = kernel.blend_color(pixels, color, alpha);
    let n = if n <= pixels.len() { n } else { 0 };
    for p in &mut pixels[n..] {
        *p = blend(*p, color, alpha);
    }
}
