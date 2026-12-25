//! Original brand artwork, rasterized offline at its existing asset densities.
//! The PNG source is retained in assets/brand; no decoder or allocation runs here.
use crate::{Canvas, Rect, layout::HEADER_LOGO};

const LOGO: &[u8; HEADER_LOGO.w as usize * HEADER_LOGO.h as usize * 4] =
    include_bytes!("../assets/brand/ogen-header.rgba");

pub(crate) fn header_logo(c: &mut Canvas<'_>) {
    logo_at(c, HEADER_LOGO);
}

/// Preserve the supplied artwork and its logical GPU texture coordinates.
/// Expansion uses the shared bounded sampler, never a second drawn emblem.
pub(crate) fn logo_at(c: &mut Canvas<'_>, bounds: Rect) {
    let (side, bytes) = if bounds.w > HEADER_LOGO.w || bounds.h > HEADER_LOGO.h {
        // Borrow the existing asset's allocation rather than const-evaluating
        // another 28,224-byte blob into the CPU renderer.
        let (side, bytes) = crate::gpu_assets::logo(3, 1);
        (side as usize, bytes)
    } else {
        (HEADER_LOGO.w as usize, LOGO.as_slice())
    };
    c.rgba_scaled_asset(
        bounds,
        bytes,
        (side, side),
        (HEADER_LOGO.w as usize, HEADER_LOGO.h as usize),
        gen_graphics::ImageId::LOGO,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use gen_graphics::{Command, ImageId, SceneFrame};

    #[test]
    fn header_retains_exact_pixels_and_expanded_logo_uses_the_existing_dense_asset() {
        let expanded_logo = crate::gpu_assets::logo(3, 1);
        assert_eq!(expanded_logo.0, 84);
        assert_eq!(expanded_logo.1.len(), 28_224);
        for opacity in [0, 1, 127, 255] {
            let mut actual = [0x8a123456; 80 * 80 + 8];
            let mut expected = actual;
            for (pixels, original) in [(&mut actual, false), (&mut expected, true)] {
                let mut c = Canvas::new(pixels, 80, 80).unwrap();
                c.opacity = opacity;
                c.set_clip(Rect::new(20, 19, 18, 21));
                if original {
                    c.rgba(HEADER_LOGO, LOGO, ImageId::LOGO);
                } else {
                    header_logo(&mut c);
                }
            }
            assert_eq!(actual, expected, "the closed header remains pixel exact");
        }
        for size in [29, 48, 64] {
            let mut actual = [0x123456; 80 * 80 + 8];
            let mut dense = actual;
            let mut low = actual;
            let bounds = Rect::new(4, 6, size, size);
            for (pixels, kind) in [(&mut actual, 0), (&mut dense, 1), (&mut low, 2)] {
                let mut c = Canvas::new(pixels, 80, 80).unwrap();
                c.opacity = 191;
                c.set_clip(Rect::new(5, 7, 60, 62));
                match kind {
                    0 => logo_at(&mut c, bounds),
                    1 => c.rgba_scaled(bounds, expanded_logo.1, (84, 84), ImageId::LOGO),
                    _ => c.rgba_scaled(bounds, LOGO, (28, 28), ImageId::LOGO),
                }
            }
            assert_eq!(actual, dense);
            assert_ne!(actual, low, "expansion must not upscale the 28px sprite");
            assert_eq!(&actual[80 * 80..], &[0x123456; 8]);
        }
    }

    #[test]
    fn both_logo_sizes_keep_the_existing_gpu_logical_source() {
        let mut commands = [Command::EMPTY; 2];
        let mut frame = SceneFrame::new(&mut commands, 1);
        let large = Rect::new(208, 32, 64, 64);
        {
            let mut c = Canvas::recording(&mut frame, 480, 800).unwrap();
            c.opacity = 191;
            header_logo(&mut c);
            logo_at(&mut c, large);
        }
        assert_eq!(frame.commands().unwrap().len(), 2);
        for (command, bounds) in frame.commands().unwrap().iter().zip([HEADER_LOGO, large]) {
            let Command::Draw(draw) = command else {
                panic!("image draw")
            };
            assert_eq!(draw.image, ImageId::LOGO);
            assert_eq!(draw.bounds, bounds);
            assert_eq!(draw.source, Rect::new(0, 0, 28, 28));
            assert_eq!(draw.alpha, 191);
        }
    }
}
