use gen_desktop::{
    Desktop, Handedness,
    appearance::{ColorTarget as C, GlassStyle, Palette, Rgb, Theme, Visual},
    preferences::MAX_BYTES,
};

#[test]
fn reference_capture_defaults_and_original_palette_are_used_for_new_desktops() {
    let d = Desktop::new();
    let v = d.appearance();
    assert_eq!(v, Visual::DEFAULT);
    assert_eq!(d.glass_refraction(), 90);
    assert_eq!(v.glass.transparency(), 100);
    assert_eq!(v.glass.border(), 0);
    assert_eq!(v.glass.concentration(), 75);
    assert_eq!(v.glass.tint(), None);
    assert_eq!(
        C::WALLPAPER.map(|c| v.color(c).value()),
        [
            0x080e1b, 0x101327, 0x237469, 0x594284, 0x263e7e, 0xa7c7ef, 0xb4c9eb
        ]
    );
    for original in 0..=255 {
        assert_eq!(v.glass.with_transparency(78).opacity(original), original);
    }
    assert!(Theme::Ogen.selected(v));
}

#[test]
fn glass_endpoints_are_exact_monotonic_and_themes_only_change_colours() {
    for original in [0, 32, 56, 80, 255] {
        let mut previous = 255;
        for transparency in 0..=100 {
            let glass = GlassStyle::DEFAULT.with_transparency(transparency);
            let alpha = glass.opacity(original);
            assert!(alpha <= previous);
            previous = alpha;
            if transparency == 0 {
                assert_eq!(alpha, 255);
            }
            if transparency == 100 {
                assert_eq!(alpha, 0);
            }
        }
    }
    let mut v = Visual::DEFAULT;
    v.glass = v
        .glass
        .with_refraction(23)
        .with_transparency(96)
        .with_border(4)
        .with_concentration(73);
    for theme in Theme::ALL {
        let themed = theme.apply(v);
        assert_eq!(themed.glass.refraction(), 23);
        assert_eq!(themed.glass.transparency(), 96);
        assert_eq!(themed.glass.border(), 4);
        assert_eq!(themed.glass.concentration(), 73);
        assert!(theme.selected(themed));
        assert_eq!(theme.apply(themed), themed);
        let mut d = Desktop::new();
        d.set_appearance(themed);
        let revision = d.revision();
        d.apply_theme(theme);
        assert_eq!(d.revision(), revision);
    }
    assert_eq!(GlassStyle::DEFAULT.with_border(255).border(), 4);
    assert_eq!(
        GlassStyle::DEFAULT.with_concentration(255).concentration(),
        100
    );
    assert_eq!(
        GlassStyle::DEFAULT.with_transparency(255).transparency(),
        100
    );
    assert_eq!(Rgb::new(0xff123456).value(), 0x123456);
}

#[test]
fn all_colours_and_styles_round_trip_within_the_unchanged_preference_capacity() {
    for theme in Theme::ALL {
        let mut d = Desktop::new();
        d.apply_theme(theme);
        d.set_handedness(Handedness::Left);
        let mut visual = d.appearance();
        visual.glass = visual
            .glass
            .with_refraction(100)
            .with_transparency(91)
            .with_border(3)
            .with_concentration(81);
        for (i, target) in C::WALLPAPER.into_iter().chain([C::Glass]).enumerate() {
            visual = visual.with_color(
                target,
                Rgb::channels(i as u8 * 29, 255 - i as u8 * 23, i as u8 * 31),
            );
        }
        d.set_appearance(visual);
        let mut bytes = [0; MAX_BYTES];
        let n = d.encode_preferences(&mut bytes, true, true);
        assert_eq!(&bytes[..5], b"OGDP\x0c");
        let (loaded, reduced, contrast) = Desktop::decode_preferences(&bytes[..n]).unwrap();
        assert_eq!(loaded.appearance(), visual);
        assert_eq!(loaded.handedness(), Handedness::Left);
        assert!(reduced && contrast);
        assert_eq!(loaded.controls(), d.controls());
        assert!(n <= 4096);
    }
    let upper = 17
        + gen_desktop::controls::GRID_CAPACITY / 2
        + Visual::ENCODED_BYTES
        + gen_desktop::orbit::MAX_BYTES
        + gen_desktop::widgets::CAPACITY * (43 + gen_desktop::widgets::tags::MAX_BYTES);
    assert_eq!(upper, 4077);
    assert!(upper <= MAX_BYTES);
    println!(
        "VISUAL_PREFS upper={upper}/{MAX_BYTES} visual={} glass={} palette={}",
        core::mem::size_of::<Visual>(),
        core::mem::size_of::<GlassStyle>(),
        core::mem::size_of::<Palette>()
    );
}

#[test]
fn v9_migrates_without_changing_refraction_widgets_holes_or_handedness() {
    let mut d = Desktop::new();
    d.set_handedness(Handedness::Left);
    d.set_glass_refraction(17);
    assert!(d.move_control(
        gen_desktop::catalog::Control::Bluetooth,
        gen_desktop::controls::Destination::Grid(63)
    ));
    let mut bytes = [0; MAX_BYTES];
    let n = d.encode_preferences(&mut bytes, false, true);
    let tail = n - Visual::ENCODED_BYTES;
    let grid = tail - 2 - gen_desktop::controls::GRID_CAPACITY / 2;
    let mut old = bytes[..grid].to_vec();
    old[4] = 9;
    for &packed in &bytes[grid..tail - 2] {
        for value in [packed & 15, packed >> 4] {
            old.push(if value == 15 || value == 12 {
                255
            } else {
                value
            });
        }
    }
    old.extend_from_slice(&bytes[tail - 2..tail]);
    let (loaded, reduced, contrast) = Desktop::decode_preferences(&old).unwrap();
    let mut expected = Visual::DEFAULT;
    expected.glass = expected
        .glass
        .with_refraction(17)
        .with_transparency(78)
        .with_border(1)
        .with_concentration(0);
    assert_eq!(loaded.appearance(), expected);
    assert_eq!(loaded.widgets().plan(), d.widgets().plan());
    assert_eq!(loaded.controls(), d.controls());
    assert_eq!(loaded.handedness(), d.handedness());
    assert!(!reduced && contrast);
}

#[test]
fn colour_extension_is_canonical_and_rejects_all_truncations_and_unknown_ranges() {
    let d = Desktop::new();
    let mut bytes = [0; MAX_BYTES];
    let n = d.encode_preferences(&mut bytes, false, false);
    let extension = n - Visual::ENCODED_BYTES;
    for (index, value) in [(0, 101), (1, 5), (2, 2), (3, 1), (27, 101)] {
        let mut bad = bytes;
        bad[extension + index] = value;
        assert!(Desktop::decode_preferences(&bad[..n]).is_err());
    }
    for length in extension..n {
        assert!(Desktop::decode_preferences(&bytes[..length]).is_err());
    }
    let mut bad = bytes;
    bad[4] = 13;
    assert!(Desktop::decode_preferences(&bad[..n]).is_err());
}

#[test]
fn v10_migrates_without_overwriting_saved_glass_and_adds_only_a_bubble_shape() {
    for (strength, transparency, border) in [(85, 78, 1), (60, 97, 0), (0, 100, 4), (100, 0, 2)] {
        let mut desktop = Desktop::new();
        let mut visual = Theme::Dawn.apply(Visual::DEFAULT);
        visual.glass = visual
            .glass
            .with_refraction(strength)
            .with_transparency(transparency)
            .with_border(border)
            .with_concentration(0);
        desktop.set_appearance(visual);
        let mut bytes = [0; MAX_BYTES];
        let n = desktop.encode_preferences(&mut bytes, false, false);
        bytes[4] = 10;
        let grid_start = n - Visual::ENCODED_BYTES - 2 - gen_desktop::controls::GRID_CAPACITY / 2;
        let index = desktop
            .controls()
            .pool_index(gen_desktop::catalog::Control::EnergySaver)
            .unwrap();
        bytes[grid_start + index / 2] |= 15 << (index % 2 * 4);
        let (loaded, _, _) = Desktop::decode_preferences(&bytes[..n - 1]).unwrap();
        assert_eq!(loaded.appearance(), visual);
        assert_eq!(loaded.appearance().glass.concentration(), 0);
        assert!(
            Desktop::decode_preferences(&bytes[..n]).is_err(),
            "v10 cannot silently accept a trailing v11 shape byte"
        );
    }
}
