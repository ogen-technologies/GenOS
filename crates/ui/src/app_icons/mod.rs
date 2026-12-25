//! OGEN application identities: prepared system SVGs, semantic accents and a
//! flat glass container. Public artwork is shared with native action symbols.
mod geometry;
mod material;
mod symbols;

use crate::{Backdrop, Canvas, Rect, icons::Icon, raster::blend, theme};
use gen_app_contract::AppId;
use geometry::Geometry;

/// Presentation depends on a trusted app identity and bounded RGB metadata,
/// never on a filename, URL or executable artwork supplied by an application.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Identity {
    symbol: Option<Icon>,
    accent: u32,
    seed: u32,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Appearance {
    pub pressed: bool,
    pub high_contrast: bool,
    pub refraction: u8,
}
impl Identity {
    pub fn resolve(id: AppId, manifest_accent: u32) -> Self {
        let symbol = match id {
            AppId::Settings => Some(Icon::Settings),
            AppId::Terminal => Some(Icon::Terminal),
            AppId::Atlas => Some(Icon::Compass),
            AppId::Camera => Some(Icon::Camera),
            AppId::Notes => Some(Icon::Note),
            AppId::Phone => Some(Icon::Call),
            AppId::Contacts => Some(Icon::People),
            AppId::Messages => Some(Icon::Message),
            _ => None,
        };
        // Non-cryptographic visual seed only. Every byte of the package identity
        // contributes; built-in artwork needs no hashing in the render loop.
        let seed = if symbol.is_none() {
            id.0.into_iter().fold(0x811c9dc5u32, |hash, byte| {
                (hash ^ u32::from(byte)).wrapping_mul(0x01000193)
            })
        } else {
            0
        };
        let accent = id.builtin_icon_color().unwrap_or_else(|| {
            // Very dark, very bright and invalid alpha bits cannot make an
            // installed app's foreground disappear against the common material.
            blend(manifest_accent & 0x00ff_ffff, 0xb6d6eb, 110)
        });
        Self {
            symbol,
            accent,
            seed,
        }
    }
    pub fn accent(self) -> u32 {
        self.accent
    }
}

/// Draw the same identity at every app entry point. Non-square animated bounds
/// keep a circular badge centred within the window's changing rectangle.
pub fn draw(c: &mut Canvas<'_>, bounds: Rect, identity: Identity, appearance: Appearance) {
    draw_on(c, bounds, identity, appearance, None);
}
/// Keep a transitioning badge inside the existing icon geometry budget, even
/// when its native window is returning to the wider Communication capsule.
pub(crate) fn transition_bounds(bounds: Rect) -> Rect {
    let size = bounds.w.min(bounds.h).min(geometry::MAX_SIZE);
    Rect::new(
        bounds.x + (bounds.w - size) / 2,
        bounds.y + (bounds.h - size) / 2,
        size,
        size,
    )
}
/// Imported artwork shares the native circular glass container and clipping.
pub fn draw_svg(
    c: &mut Canvas<'_>,
    bounds: Rect,
    icon: &gen_app_contract::icons::SvgIcon,
    appearance: Appearance,
    backdrop: Option<Backdrop<'_>>,
) {
    let Some(mut g) = Geometry::new(bounds) else {
        return;
    };
    if appearance.pressed {
        g = g.inset((g.size / 24).clamp(1, 2));
    }
    material::draw(c, g, appearance, backdrop);
    let size = g.size * 3 / 5;
    let left = bounds.x + (bounds.w - size) / 2;
    let top = bounds.y + (bounds.h - size) / 2;
    // Canvas strokes use Q8 throughout; preserve subpixel coordinates and
    // thickness just like the built-in identities.
    let point = |(x, y): (i32, i32)| (left * 256 + x * size / 24, top * 256 + y * size / 24);
    for line in icon.segments() {
        let color =
            if appearance.high_contrast || line.color == gen_app_contract::icons::CURRENT_COLOR {
                theme::INK
            } else {
                line.color
            };
        c.stroke_line(
            point(line.from),
            point(line.to),
            (i32::from(line.width) * size / 24).max(176),
            color,
            255,
        );
    }
}
pub(crate) fn draw_container(
    c: &mut Canvas<'_>,
    bounds: Rect,
    appearance: Appearance,
    backdrop: Option<Backdrop<'_>>,
) {
    if let Some(g) = Geometry::new(bounds) {
        material::draw(c, g, appearance, backdrop);
    }
}
/// The caller supplies its existing filtered backdrop. No per-icon texture or
/// blur is created; tiny previews use a simple translucent material instead.
pub fn draw_on(
    c: &mut Canvas<'_>,
    bounds: Rect,
    identity: Identity,
    appearance: Appearance,
    backdrop: Option<Backdrop<'_>>,
) {
    let Some(mut g) = Geometry::new(bounds) else {
        return;
    };
    if appearance.pressed {
        g = g.inset((g.size / 24).clamp(1, 2));
    }
    let accent = identity.accent;
    let light = if appearance.high_contrast {
        0xffffff
    } else {
        blend(
            accent,
            theme::INK,
            if identity.symbol.is_none() { 192 } else { 64 },
        )
    };
    material::draw(c, g, appearance, backdrop);
    let colors = symbols::Colors { light, accent };
    symbols::draw(c, g, identity.symbol, identity.seed, colors);
}
