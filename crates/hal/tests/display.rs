use gen_hal::{
    display::{DisplayConfig, DmaLayout, Layout},
    viewport::Viewport,
};

#[test]
fn modern_modes_preserve_touch_geometry_and_bound_dma_after_pixels() {
    for (w, h, logical_h, dma_mib) in [
        (480, 800, 800, 2),
        (800, 1280, 800, 4),
        (720, 1600, 1068, 6),
        (1080, 2400, 1068, 10),
        (1440, 3200, 1068, 18),
        (1200, 2600, 1040, 12),
        (2160, 3840, 852, 32),
        (1600, 4000, 1200, 26),
    ] {
        let mode = DisplayConfig::new(w, h, Layout::Adaptive).unwrap();
        assert_eq!(mode.logical_height, logical_h);
        assert!(mode.compositor_bytes() < 16 * 1024 * 1024);
        let dma =
            DmaLayout::new(mode.framebuffer_bytes(), 65536, 0x200000, 64 * 1024 * 1024).unwrap();
        assert_eq!(dma.reserved_bytes, dma_mib * 1024 * 1024);
        assert!(dma.scratch_offset >= mode.framebuffer_bytes());
        assert_eq!(dma.scratch_offset % 4096, 0);
        assert!(dma.scratch_offset + 65536 <= dma.reserved_bytes);
        let v = Viewport::fit(w, h, 480, logical_h).unwrap();
        for (x, y) in [
            (0, 0),
            (240, logical_h / 2),
            (240, logical_h - 56),
            (479, logical_h - 1),
        ] {
            // Pixel centre selection is shared with the host test adapter.
            let px = v.left + ((2 * x + 1) * v.width / (2 * 480)).min(v.width - 1);
            let py = v.top + ((2 * y + 1) * v.height / (2 * logical_h)).min(v.height - 1);
            let p = v.logical_point(px as u32, py as u32).unwrap();
            assert!((p.0 - x as i32).abs() <= 1 && (p.1 - y as i32).abs() <= 1);
        }
        assert_eq!(v.logical_point(w as u32, h as u32), None);
    }
}

#[test]
fn unsupported_modes_and_overflow_fail_before_memory_is_reserved() {
    for (w, h) in [
        (0, 0),
        (479, 800),
        (480, 799),
        (2400, 1080),
        (2160, 4096),
        (480, 2000),
        (usize::MAX, usize::MAX),
    ] {
        assert!(DisplayConfig::new(w, h, Layout::Adaptive).is_err());
    }
    for (pixels, scratch, block, budget) in [
        (usize::MAX, 65536, 0x200000, usize::MAX),
        (1024, usize::MAX, 0x200000, usize::MAX),
        (0, 65536, 0x200000, 0x200000),
        (1024, 65536, 0, 0x200000),
        (1024, 65536, 6000, 0x200000),
        (1440 * 3200 * 4, 65536, 0x200000, 4 * 1024 * 1024),
    ] {
        assert!(DmaLayout::new(pixels, scratch, block, budget).is_err());
    }
}

#[test]
fn classic_is_explicit_and_does_not_change_physical_definition() {
    let adaptive = DisplayConfig::new(1440, 3200, Layout::Adaptive).unwrap();
    let classic = DisplayConfig::new(1440, 3200, Layout::Classic).unwrap();
    assert_eq!(classic.logical_height, 800);
    assert_eq!(classic.framebuffer_bytes(), adaptive.framebuffer_bytes());
    assert!(classic.compositor_bytes() < adaptive.compositor_bytes());
    let viewport = Viewport::fit(1440, 3200, 480, 800).unwrap();
    assert_eq!((viewport.left, viewport.top), (0, 400));
    assert_eq!(viewport.logical_point(500, 10), None);
}

#[test]
fn desktop_is_explicit_and_owns_a_complete_private_source_with_separate_budgets() {
    for (w, h, bytes) in [
        (800, 600, 9_995_776),
        (1280, 800, 21_147_776),
        (1600, 1000, 32_955_776),
    ] {
        assert!(DisplayConfig::new(w, h, Layout::Adaptive).is_err());
        let display = DisplayConfig::new(w, h, Layout::Desktop).unwrap();
        assert_eq!((display.logical_width, display.logical_height), (w, h));
        assert_eq!(display.private_source_pixels(), w * h);
        assert_eq!(display.compositor_bytes(), bytes);
        assert!(bytes <= display.compositor_budget());
        assert_eq!(display.compositor_budget(), 32 * 1024 * 1024);
        assert_eq!(display.presentation_budget(), 8 * 1024 * 1024);
    }
    for (w, h) in [
        (799, 600),
        (800, 599),
        (1604, 1000),
        (1600, 1004),
        (804, 1000),
        (1281, 800),
    ] {
        assert!(DisplayConfig::new(w, h, Layout::Desktop).is_err());
    }
}

#[test]
fn full_hd_desktop_uses_150_percent_density_with_bounded_scanout_and_exact_input() {
    let display = DisplayConfig::new(1920, 1080, Layout::Desktop).unwrap();
    assert_eq!((display.width, display.height), (1920, 1080));
    assert_eq!((display.logical_width, display.logical_height), (1280, 720));
    assert_eq!(display.framebuffer_bytes(), 8_294_400);
    assert!(display.framebuffer_bytes() <= 8 * 1024 * 1024);
    assert_eq!(display.compositor_bytes(), 19_048_576);
    assert!(display.compositor_bytes() <= display.compositor_budget());
    assert_eq!(display.compositor_budget(), 32 * 1024 * 1024);
    assert_eq!(display.presentation_budget(), 8 * 1024 * 1024);
    let viewport = Viewport::fit(1920, 1080, 1280, 720).unwrap();
    assert_eq!(
        (viewport.left, viewport.top, viewport.width, viewport.height),
        (0, 0, 1920, 1080)
    );
    for (physical, logical) in [
        ((0, 0), (0, 0)),
        ((960, 540), (640, 360)),
        ((1919, 1079), (1279, 719)),
    ] {
        assert_eq!(
            viewport.logical_point(physical.0, physical.1),
            Some(logical)
        );
    }
    assert!(DisplayConfig::new(1920, 1200, Layout::Desktop).is_err());
    assert!(DisplayConfig::new(1920, 1080, Layout::Adaptive).is_err());
}

#[test]
fn ultrawide_is_explicit_and_keeps_proportions_and_separate_memory_reservations() {
    let d = DisplayConfig::new(3440, 1440, Layout::Desktop).unwrap();
    assert_eq!((d.logical_width, d.logical_height), (2292, 960));
    assert_eq!(d.framebuffer_bytes(), 19_814_400);
    assert_eq!(d.compositor_bytes(), 45_262_336);
    assert!(d.compositor_bytes() <= d.compositor_budget());
    assert_eq!(d.compositor_budget(), 48 * 1024 * 1024);
    assert_eq!(d.presentation_budget(), 8 * 1024 * 1024);
    let v = Viewport::fit(d.width, d.height, d.logical_width, d.logical_height).unwrap();
    assert_eq!((v.left, v.top, v.width, v.height), (1, 0, 3438, 1440));
    for (x, y) in [(0, 0), (1146, 480), (2291, 959)] {
        let px = v.left + (2 * x + 1) * v.width / (2 * d.logical_width);
        let py = v.top + (2 * y + 1) * v.height / (2 * d.logical_height);
        assert_eq!(
            v.logical_point(px as u32, py as u32),
            Some((x as i32, y as i32))
        );
    }
    assert_eq!(v.logical_point(0, 0), None);
    for (w, h) in [(3440, 1444), (3444, 1440), (3840, 2160), (usize::MAX, 1440)] {
        assert!(DisplayConfig::new(w, h, Layout::Desktop).is_err());
    }
}
