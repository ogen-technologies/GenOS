//! System-owned Gen-UIX materials. Colour identifies content and state, never
//! a large surface. Views choose a role, not an RGB value or an opacity.
use crate::{Backdrop, Canvas, Rect, theme};

/// Shared edit-mode lift: exterior work only; no extra blur or surface cache.
pub(crate) fn edit_lift(c: &mut Canvas<'_>, rect: Rect, radius: i32, elevation: u8) {
    if elevation > 0 {
        c.shadow(rect, radius, 5, elevation);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Material {
    Card,
    Inset,
    Overlay,
    Keyboard,
    Key,
    Control,
    Window,
    Shell,
    Notice,
}
#[derive(Clone, Copy)]
struct Recipe {
    tint: u32,
    opacity: u8,
    roughness: u8,
    border: u8,
    shadow: bool,
}
impl Material {
    const fn recipe(self) -> Recipe {
        let (tint, opacity, roughness, border, shadow) = match self {
            Self::Card => (theme::PANEL, 56, 96, 12, false),
            Self::Inset => (theme::DEEP, 32, 24, 12, false),
            Self::Overlay => (theme::PANEL, 56, 96, 12, true),
            Self::Keyboard => (theme::PANEL, 56, 96, 12, false),
            Self::Key => (0x53565b, 56, 24, 22, false),
            Self::Control => (0x36393e, 32, 24, 12, false),
            Self::Window => (theme::DEEP, 255, 0, 0, false),
            Self::Shell => (theme::DEEP, 88, 180, 24, true),
            Self::Notice => (theme::PANEL, 56, 96, 12, true),
        };
        Recipe {
            tint,
            opacity,
            roughness,
            border,
            shadow,
        }
    }
    pub(crate) fn paint(
        self,
        c: &mut Canvas<'_>,
        bounds: Rect,
        radius: i32,
        backdrop: Option<Backdrop<'_>>,
        contrast: bool,
    ) {
        if self == Self::Window {
            // One opaque, line-rendered canvas. Never sample a launcher texture
            // through a native window, including during partial redraws.
            if contrast {
                c.round_rect(bounds, radius, theme::DEEP, 255);
            } else {
                c.gradient(bounds, radius, theme::WINDOW_TOP, theme::WINDOW_BOTTOM, 255);
            }
            return;
        }
        let recipe = self.recipe();
        if recipe.shadow && c.graphics_mode().optics() {
            c.shadow(bounds, radius, 6, 36);
        }
        let border = if contrast {
            1
        } else {
            i32::from(c.glass_style().border())
        };
        let framed = recipe.border > 0 && border > 0;
        if framed {
            c.round_rect(
                bounds,
                radius,
                theme::INK,
                if contrast { 96 } else { recipe.border },
            );
        }
        let border = if framed {
            border.min(bounds.w.min(bounds.h).max(0) / 2)
        } else {
            0
        };
        let inner = bounds.inset(border);
        let radius = (radius - border).max(0);
        if contrast {
            // Accessibility is the explicit opaque fallback; it never depends
            // on the colour or detail of the wallpaper behind the text.
            c.round_rect(
                inner,
                radius,
                if self == Self::Key {
                    0x303236
                } else {
                    theme::DEEP
                },
                255,
            );
        } else if let Some(backdrop) = backdrop {
            c.optical_glass(
                inner,
                backdrop,
                Rect::new(
                    inner.x.saturating_add(c.offset_x),
                    inner.y.saturating_add(c.offset_y),
                    inner.w,
                    inner.h,
                ),
                radius,
                c.material_glass(
                    c.material_refraction(),
                    recipe.tint,
                    recipe.opacity,
                    recipe.roughness,
                ),
            );
        } else {
            // Inherited surfaces never sample an unrelated wallpaper through
            // their parent. Keep content cards raised and input wells recessed.
            match self {
                Self::Card => c.gradient(
                    inner,
                    radius,
                    theme::SURFACE_TOP,
                    theme::SURFACE_BOTTOM,
                    144,
                ),
                Self::Inset => c.round_rect(inner, radius, 0, 48),
                // Without a prepared glass source, readable input surfaces use
                // the neutral opaque fallback; text must not show through keys.
                Self::Keyboard | Self::Overlay | Self::Shell => c.gradient(
                    inner,
                    radius,
                    theme::SURFACE_TOP,
                    theme::SURFACE_BOTTOM,
                    255,
                ),
                _ => c.round_rect(inner, radius, recipe.tint, recipe.opacity),
            }
        }
    }
}

/// Inverse key feedback is a small, deliberately light foreground affordance.
pub(crate) fn key_preview(c: &mut Canvas<'_>, rect: Rect, radius: i32) {
    if c.graphics_mode().optics() {
        c.shadow(rect, radius, 4, 48);
    }
    c.round_rect(rect, radius, theme::INK, 255);
    c.gradient(rect.inset(1), (radius - 1).max(0), 0xf1f3f5, 0xd3d7dd, 255);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn glass_materials_are_neutral_and_keep_the_backdrop_visible() {
        for material in [
            Material::Card,
            Material::Inset,
            Material::Overlay,
            Material::Keyboard,
            Material::Key,
            Material::Control,
            Material::Notice,
        ] {
            let r = material.recipe();
            let channels = [(r.tint >> 16) & 255, (r.tint >> 8) & 255, r.tint & 255];
            assert!(channels.iter().max().unwrap() - channels.iter().min().unwrap() <= 10);
            assert!(
                r.opacity <= 80,
                "normal glass keeps at least 68% transmission before the rim reflection"
            );
            let mut pixels = [0; 64];
            let source =
                core::array::from_fn::<_, 64, _>(|i| if i % 8 < 4 { 0x181818 } else { 0x888888 });
            material.paint(
                &mut Canvas::new(&mut pixels, 8, 8).unwrap(),
                Rect::new(0, 0, 8, 8),
                0,
                Some(Backdrop::Pixels(&source)),
                false,
            );
            assert_ne!(
                pixels[3 * 8 + 2],
                pixels[3 * 8 + 5],
                "{material:?} hides its backdrop"
            );
            material.paint(
                &mut Canvas::new(&mut pixels, 8, 8).unwrap(),
                Rect::new(0, 0, 8, 8),
                0,
                Some(Backdrop::Pixels(&source)),
                true,
            );
            assert_eq!(pixels[3 * 8 + 2], pixels[3 * 8 + 5]);
        }
    }
}
