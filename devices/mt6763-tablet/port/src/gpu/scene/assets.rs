//! Cold upload of the system assets in the row order used by the OGEN shaders.
//! The caller owns the destination until the upload is published.
use super::Binding;
use gen_graphics::{
    GlyphMap, GraphicsError as Error, ImageId, ImagePixels, ImageUpload,
    batch::WHITE,
    resources::{Content, Format},
};

pub struct Upload<'a> {
    image: ImageUpload<'a>,
    binding: Binding,
}

impl<'a> Upload<'a> {
    pub fn new(image: ImageUpload<'a>, binding: Binding) -> Result<Self, Error> {
        let surface = binding.surface();
        if (surface.content != Content::Public && image.id != ImageId::VECTOR)
            || (surface.width, surface.height) != (image.width, image.height)
            || binding.logical() != [image.logical_width, image.logical_height]
            || (image.id != ImageId::FONT && image.glyphs.is_some())
        {
            return Err(Error::Invalid);
        }
        let pixels = surface.width as usize * surface.height as usize;
        let format = match (image.id, image.pixels) {
            (ImageId::FONT, ImagePixels::Alpha(data) | ImagePixels::AlphaRuns(data)) => {
                match image.pixels {
                    ImagePixels::Alpha(_) if data.len() != pixels => return Err(Error::Invalid),
                    ImagePixels::AlphaRuns(_) => {
                        gen_graphics::alpha::Runs::new(data, pixels)?;
                    }
                    _ => {}
                }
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
                Format::Alpha8
            }
            (ImageId::WALLPAPER, ImagePixels::Xrgb(data)) if data.len() == pixels => Format::Xrgb8,
            (ImageId::LOGO | ImageId::VECTOR, ImagePixels::Rgba(data))
                if data.len() == pixels * 4 =>
            {
                Format::Rgba8
            }
            (WHITE, ImagePixels::Rgba(data)) if pixels == 1 && data == [255; 4] => Format::Rgba8,
            _ => return Err(Error::Invalid),
        };
        if surface.format != format {
            return Err(Error::Invalid);
        }
        Ok(Self { image, binding })
    }

    pub const fn glyphs(&self) -> Option<GlyphMap> {
        self.image.glyphs
    }

    pub fn stage(&self, destination: &mut [u8]) -> Result<usize, Error> {
        let surface = self.binding.surface();
        let width = surface.width as usize;
        let row_bytes = width * surface.format.bytes();
        let out = destination
            .get_mut(..self.binding.bytes())
            .ok_or(Error::Capacity)?;
        let mut runs = match self.image.pixels {
            ImagePixels::AlphaRuns(bytes) => Some(gen_graphics::alpha::Runs::new(
                bytes,
                width * surface.height as usize,
            )?),
            _ => None,
        };
        // The shared shader uses v=1-y. Retained targets use the same row
        // order; physical scanout instead uses increasing display rows.
        for (y, row) in out.chunks_exact_mut(surface.stride_bytes).rev().enumerate() {
            let (pixels, padding) = row.split_at_mut(row_bytes);
            match self.image.pixels {
                ImagePixels::AlphaRuns(_) => runs.as_mut().ok_or(Error::Invalid)?.fill(pixels)?,
                ImagePixels::Alpha(data) | ImagePixels::Rgba(data) => {
                    pixels.copy_from_slice(&data[y * row_bytes..(y + 1) * row_bytes]);
                }
                ImagePixels::Xrgb(data) => {
                    for (out, pixel) in pixels
                        .chunks_exact_mut(4)
                        .zip(&data[y * width..(y + 1) * width])
                    {
                        out.copy_from_slice(&(pixel & 0x00ff_ffff).to_le_bytes());
                    }
                }
            }
            padding.fill(0);
        }
        Ok(out.len())
    }
}
