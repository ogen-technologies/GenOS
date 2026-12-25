use gen_hal::{PixelRect, Surface};

#[test]
fn regional_copy_matches_full_scaling_and_preserves_stride_margins_and_guards() {
    let (width, height) = (480, 800);
    let area = PixelRect {
        x: 160,
        y: 304,
        width: 160,
        height: 160,
    };
    let initial = vec![0x123456; width * height];
    let mut changed = initial.clone();
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            changed[y * width + x] = (y * width + x) as u32;
        }
    }
    for (native_w, native_h) in [(480, 800), (800, 1280), (241, 403), (1000, 900)] {
        let stride = native_w + 7;
        let mut full = vec![0xdeadbeef; stride * native_h + 1];
        let mut regional = full.clone();
        Surface::new(&mut full, native_w, native_h, stride)
            .unwrap()
            .blit(&changed, width, height)
            .unwrap();
        let mut surface = Surface::new(&mut regional, native_w, native_h, stride).unwrap();
        surface.blit(&initial, width, height).unwrap();
        let footprint = surface.damage_region(width, height, area).unwrap();
        let before = surface.pixels().to_vec();
        surface.blit_region(&changed, width, height, area).unwrap();
        for y in 0..native_h {
            for x in 0..native_w {
                if !(footprint.x..footprint.x + footprint.width).contains(&x)
                    || !(footprint.y..footprint.y + footprint.height).contains(&y)
                {
                    assert_eq!(before[y * stride + x], surface.pixels()[y * stride + x]);
                }
            }
        }
        assert!(
            full == regional,
            "different scaling in {native_w}x{native_h}"
        );
        assert_eq!(*regional.last().unwrap(), 0xdeadbeef);
        for row in 0..native_h {
            assert!(
                regional[row * stride + native_w..(row + 1) * stride]
                    .iter()
                    .all(|p| *p == 0xdeadbeef)
            );
        }
    }
}

#[test]
fn malformed_damage_is_rejected_before_any_display_write() {
    let mut pixels = vec![0xabcdef; 100];
    for region in [
        PixelRect {
            x: usize::MAX,
            y: 0,
            width: 2,
            height: 1,
        },
        PixelRect {
            x: 0,
            y: usize::MAX,
            width: 1,
            height: 2,
        },
        PixelRect {
            x: 9,
            y: 9,
            width: 2,
            height: 2,
        },
        PixelRect {
            x: 0,
            y: 0,
            width: 0,
            height: 1,
        },
    ] {
        let mut s = Surface::new(&mut pixels, 10, 10, 10).unwrap();
        assert!(s.blit_region(&[0; 100], 10, 10, region).is_err());
        assert!(pixels.iter().all(|p| *p == 0xabcdef));
    }
}

#[test]
fn filtered_edge_updates_handle_single_pixel_axes_downscaling_and_strip_boundaries() {
    for (width, height, native_w, native_h) in
        [(1, 3, 3, 9), (3, 1, 9, 3), (2, 2, 1, 1), (257, 2, 514, 4)]
    {
        let mut source = vec![0x123456; width * height];
        let stride = native_w + 1;
        let mut regional = vec![0xdeadbeef; stride * native_h + 1];
        let mut full = regional.clone();
        Surface::new(&mut regional, native_w, native_h, stride)
            .unwrap()
            .blit(&source, width, height)
            .unwrap();
        source[width * height - 1] = 0xffffff;
        Surface::new(&mut regional, native_w, native_h, stride)
            .unwrap()
            .blit_region(
                &source,
                width,
                height,
                PixelRect {
                    x: width - 1,
                    y: height - 1,
                    width: 1,
                    height: 1,
                },
            )
            .unwrap();
        Surface::new(&mut full, native_w, native_h, stride)
            .unwrap()
            .blit(&source, width, height)
            .unwrap();
        assert_eq!(full, regional, "edge update differs for {width}x{height}");
        assert_eq!(*regional.last().unwrap(), 0xdeadbeef);
        for row in 0..native_h {
            assert_eq!(regional[row * stride + native_w], 0xdeadbeef);
        }
    }
}
