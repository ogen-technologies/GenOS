//! Compact integer instances shared by the trusted encoder and GPU pipeline.
//! Coordinates/parameters stay exact until the vertex shader converts them.
//! No allocation, floating-point work, device address or application shader.
//!
//! The 88-byte wire layout is bounds (16), two RGBA8 colours (8), six
//! parameters + primitive + padding (32), clip edges (16), source bounds (16).
//! Parameters keep Draw's units: Q8 for lines/rings and glass thickness, bytes
//! for image/glass tint and roughness, percent for glass strength. The filtered
//! image ID packed in Draw parameter 5 is only a binding key; its upper bits
//! never enter the instance. Normalization belongs to
//! the backend shaders, using per-texture logical/atlas scale constants.
use crate::{Draw, GlyphMap, GraphicsError, ImageId, Primitive};

pub const WORDS: usize = 22;
pub const BYTES: usize = WORDS * 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Pipeline {
    Geometry,
    Texture,
    /// Untinted rectangular retained surface whose RGB already includes alpha.
    /// The backend must use premultiplied source-over for this pipeline.
    Layer,
    Glass,
    Backdrop,
}
/// Rectangular images and atlas glyphs do not need a general curve solver.
/// Rounded images deliberately keep the geometric path and its exact radius.
pub const fn pipeline(draw: &Draw) -> Pipeline {
    match draw.primitive {
        Primitive::Glass => Pipeline::Glass,
        Primitive::Backdrop => Pipeline::Backdrop,
        Primitive::Glyph => Pipeline::Texture,
        Primitive::Layer => Pipeline::Layer,
        Primitive::Image if draw.parameters[0] == 0 => Pipeline::Texture,
        _ => Pipeline::Geometry,
    }
}
/// Backend-neutral attribute formats. Each driver maps these to its own API.
#[derive(Clone, Copy)]
pub enum Format {
    Signed32x4,
    Unorm8x4,
}
#[derive(Clone, Copy)]
pub struct Attribute {
    pub offset: u32,
    pub format: Format,
}
pub const ATTRIBUTES: [Attribute; 7] = [
    Attribute {
        offset: 0,
        format: Format::Signed32x4,
    },
    Attribute {
        offset: 16,
        format: Format::Unorm8x4,
    },
    Attribute {
        offset: 20,
        format: Format::Unorm8x4,
    },
    Attribute {
        offset: 24,
        format: Format::Signed32x4,
    },
    Attribute {
        offset: 40,
        format: Format::Signed32x4,
    },
    Attribute {
        offset: 56,
        format: Format::Signed32x4,
    },
    Attribute {
        offset: 72,
        format: Format::Signed32x4,
    },
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Instance([u32; WORDS]);
impl Instance {
    pub fn new(draw: Draw, font: &GlyphMap) -> Result<Self, GraphicsError> {
        if draw.primitive == Primitive::Shadow
            && (!(1..=4096).contains(&draw.bounds.w)
                || !(1..=4096).contains(&draw.bounds.h)
                || !(1..=24).contains(&draw.parameters[1])
                || draw.parameters[0] < draw.parameters[1]
                || draw.parameters[0] > draw.bounds.w.min(draw.bounds.h) / 2
                || draw.parameters[2..] != [0; 4]
                || draw.top != draw.bottom)
        {
            return Err(GraphicsError::Invalid);
        }
        if draw.primitive == Primitive::Layer
            && (!(matches!(draw.image, ImageId(9..=11) | ImageId::VECTOR)
                || draw.image.presentation())
                || !(1..=4096).contains(&draw.bounds.w)
                || !(1..=4096).contains(&draw.bounds.h)
                || draw.source.w != draw.bounds.w
                || draw.source.h != draw.bounds.h
                || draw.source.x < 0
                || draw.source.y < 0
                || draw
                    .source
                    .x
                    .checked_add(draw.source.w)
                    .is_none_or(|right| right > 4096)
                || draw
                    .source
                    .y
                    .checked_add(draw.source.h)
                    .is_none_or(|bottom| bottom > 4096)
                || draw.top != 0
                || draw.bottom != 0
                || draw.parameters != [0; 6])
        {
            return Err(GraphicsError::Invalid);
        }
        if draw.primitive == Primitive::Backdrop
            && (draw.image != ImageId::WALLPAPER
                || draw.bounds.x != 0
                || draw.bounds.y != 0
                || !(1..=4096).contains(&draw.bounds.w)
                || !(1..=4096).contains(&draw.bounds.h)
                || draw.source.w != draw.bounds.w
                || draw.source.h != draw.bounds.h
                || !(-crate::wallpaper::MAX_X..=crate::wallpaper::MAX_X).contains(&draw.source.x)
                || !(-crate::wallpaper::MAX_Y..=crate::wallpaper::MAX_Y).contains(&draw.source.y)
                || draw.clip != draw.bounds
                || draw.alpha != 255
                || draw.top != 0
                || draw.bottom != 0
                || !(0..=255).contains(&draw.parameters[0])
                || !(0..=255).contains(&draw.parameters[1])
                || draw.parameters[2..] != [0; 4])
        {
            return Err(GraphicsError::Invalid);
        }
        if draw.primitive == Primitive::Glass
            && (draw.bounds.w <= 0
                || draw.bounds.h <= 0
                || draw.bounds.w > 4096
                || draw.bounds.h > 4096
                || !(0..=2048).contains(&draw.parameters[0])
                || draw.parameters[0] > draw.bounds.w.min(draw.bounds.h) / 2
                || !(0..=crate::glass::MAX_THICKNESS_Q8).contains(&draw.parameters[1])
                || crate::glass::canonical_edge_q8(draw.parameters[2]).is_none()
                || !(0..=100).contains(&draw.parameters[3])
                || !(0..=255).contains(&draw.parameters[4])
                || !crate::glass::valid_sampling(draw.parameters[5])
                || draw.source.w <= 0
                || draw.source.h <= 0
                || draw.source.w > 4096
                || draw.source.h > 4096
                || !matches!(draw.image, ImageId(1 | 2 | 3 | 6)))
        {
            return Err(GraphicsError::Invalid);
        }
        let (source, mut p) = if draw.primitive == Primitive::Glyph {
            (
                font.glyph(draw.parameters[0] as usize)
                    .ok_or(GraphicsError::Invalid)?,
                [0; 6],
            )
        } else {
            (draw.source, draw.parameters)
        };
        if draw.primitive == Primitive::Glass {
            p[2] = crate::glass::canonical_edge_q8(p[2]).ok_or(GraphicsError::Invalid)?;
            p[5] &= 255;
        }
        let right = draw
            .clip
            .x
            .checked_add(draw.clip.w)
            .ok_or(GraphicsError::Invalid)?;
        let bottom = draw
            .clip
            .y
            .checked_add(draw.clip.h)
            .ok_or(GraphicsError::Invalid)?;
        Ok(Self([
            draw.bounds.x as u32,
            draw.bounds.y as u32,
            draw.bounds.w as u32,
            draw.bounds.h as u32,
            rgba(draw.top, draw.alpha),
            rgba(draw.bottom, draw.alpha),
            p[0] as u32,
            p[1] as u32,
            p[2] as u32,
            p[3] as u32,
            p[4] as u32,
            p[5] as u32,
            draw.primitive as u32,
            0,
            draw.clip.x as u32,
            draw.clip.y as u32,
            right as u32,
            bottom as u32,
            source.x as u32,
            source.y as u32,
            source.w as u32,
            source.h as u32,
        ]))
    }
    pub const fn words(&self) -> &[u32; WORDS] {
        &self.0
    }
}

/// The transport is little-endian: the lowest byte is R, followed by G, B, A.
/// Coverage belongs to Draw::alpha; source colour high bits never override it.
fn rgba(rgb: u32, alpha: u8) -> u32 {
    ((rgb >> 16) & 255) | (rgb & 0xff00) | ((rgb & 255) << 16) | (u32::from(alpha) << 24)
}
