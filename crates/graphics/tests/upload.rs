use gen_graphics::{GraphicsError, ImageId, ImagePixels, ImageUpload};

#[test]
fn high_density_font_atlases_keep_native_texel_extents_above_the_logical_canvas_limit() {
    let mut upload = ImageUpload {
        id: ImageId::FONT,
        width: 2048,
        height: 5952,
        logical_width: 2048,
        logical_height: 5952,
        pixels: ImagePixels::Alpha(&[]),
        glyphs: None,
    };
    assert_eq!(upload.validate_extent(8192), Ok(2048 * 5952));
    assert_eq!(upload.validate_extent(4096), Err(GraphicsError::Invalid));
    upload.id = ImageId::WALLPAPER;
    assert_eq!(upload.validate_extent(8192), Err(GraphicsError::Invalid));
    upload.logical_width = 480;
    upload.logical_height = 1200;
    assert_eq!(upload.validate_extent(8192), Ok(2048 * 5952));
    for (w, h, lw, lh) in [
        (0, 1, 1, 1),
        (1, 0, 1, 1),
        (1, 1, 0, 1),
        (1, 1, 1, 0),
        (1, 1, 4097, 1),
        (u32::MAX, u32::MAX, 480, 800),
    ] {
        upload.width = w;
        upload.height = h;
        upload.logical_width = lw;
        upload.logical_height = lh;
        assert_eq!(upload.validate_extent(8192), Err(GraphicsError::Invalid));
    }
}
