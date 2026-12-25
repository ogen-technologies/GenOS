//! Offline, licensed image assets; native geometry remains independent of density.
use gen_graphics::Rect;

/// Fill an existing logical surface with the common immutable wallpaper.
/// Used by renderers and storage-free hardware qualification alike.
pub fn wallpaper(pixels: &mut [u32]) -> Result<(), gen_graphics::GraphicsError> {
    let pixels = pixels
        .get_mut(..crate::PIXELS)
        .ok_or(gen_graphics::GraphicsError::Invalid)?;
    crate::effects::wallpaper(pixels);
    Ok(())
}
mod one {
    include!("../assets/gpu/font-1x.rs");
}
mod three {
    include!("../assets/gpu/font-3x.rs");
}
mod five {
    include!("../assets/gpu/font-5x.rs");
}
const _: () = {
    assert!(one::ICON_BASE == three::ICON_BASE && three::ICON_BASE == five::ICON_BASE);
    assert!(
        one::ICON_BASE_HEIGHT < one::HEIGHT
            && three::ICON_BASE_HEIGHT < three::HEIGHT
            && five::ICON_BASE_HEIGHT < five::HEIGHT
    );
};
pub struct FontAtlas {
    pub width: u32,
    pub height: u32,
    pub pixels: &'static [u8],
    glyphs: &'static [(u16, u16, u16, u16)],
}
impl FontAtlas {
    pub const fn for_width(physical: usize, logical: usize) -> Self {
        if physical <= logical {
            Self {
                width: one::WIDTH,
                height: one::HEIGHT,
                pixels: include_bytes!("../assets/gpu/font-1x.rle"),
                glyphs: one::GLYPHS,
            }
        } else if physical <= logical.saturating_mul(3) {
            Self {
                width: three::WIDTH,
                height: three::HEIGHT,
                pixels: include_bytes!("../assets/gpu/font-3x.rle"),
                glyphs: three::GLYPHS,
            }
        } else {
            Self {
                width: five::WIDTH,
                height: five::HEIGHT,
                pixels: include_bytes!("../assets/gpu/font-5x.rle"),
                glyphs: five::GLYPHS,
            }
        }
    }
    pub fn mapping(&self) -> gen_graphics::GlyphMap {
        gen_graphics::GlyphMap(self.glyphs)
    }
    pub fn glyph(&self, index: usize) -> Option<Rect> {
        self.glyphs
            .get(index)
            .map(|&(x, y, w, h)| Rect::new(i32::from(x), i32::from(y), i32::from(w), i32::from(h)))
    }
}

pub const fn logo(physical: usize, logical: usize) -> (u32, &'static [u8]) {
    if physical <= logical {
        (28, include_bytes!("../assets/brand/ogen-header.rgba"))
    } else if physical <= logical.saturating_mul(3) {
        (84, include_bytes!("../assets/brand/ogen-header-3x.rgba"))
    } else {
        (140, include_bytes!("../assets/brand/ogen-header-5x.rgba"))
    }
}

/// Select the same system assets as the runtime viewport, at compile time
/// when a board has a fixed panel.
pub const fn for_extent([width, height]: [usize; 2]) -> (FontAtlas, (u32, &'static [u8])) {
    let Some(view) = gen_hal::viewport::Viewport::fit(width, height, crate::WIDTH, crate::HEIGHT)
    else {
        panic!("invalid fixed display extent");
    };
    (
        FontAtlas::for_width(view.width, crate::WIDTH),
        logo(view.width, crate::WIDTH),
    )
}
