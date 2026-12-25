use gen_graphics::{Command, ImageId, Primitive, SceneFrame, glass::Glass};
use gen_shell::Shell;
use gen_ui::{
    Action, Backdrop, Canvas, MaterialBackdrop, Modal, Phase, Rect, Renderer, UiState, layout,
};

const SIZE: usize = 128;

#[test]
fn composed_transmission_stays_filtered_while_refraction_and_sharp_reflections_survive() {
    let black = vec![0; SIZE * SIZE];
    let white = vec![0xffffff; SIZE * SIZE];
    let filtered = background();
    let bounds = Rect::new(16, 16, 96, 96);
    let render = |sharp: &[u32], filtered: &[u32], strength| {
        let mut out = vec![0; SIZE * SIZE];
        Canvas::new(&mut out, SIZE, SIZE)
            .unwrap()
            .with_material_backdrop(MaterialBackdrop::composed(
                Backdrop::Pixels(sharp),
                Backdrop::Pixels(filtered),
            ))
            .optical_glass(
                bounds,
                Backdrop::Pixels(sharp),
                bounds,
                48,
                Glass::new(strength, 0x112233, 56).with_roughness(96),
            );
        out
    };
    let flat = render(&black, &filtered, 0);
    let optical = render(&black, &filtered, 85);
    let reflected = render(&white, &filtered, 85);
    let changed_filter = render(&black, &white, 85);
    for y in 48..80 {
        for x in 48..80 {
            let at = y * SIZE + x;
            assert_eq!(optical[at], flat[at], "the centre stays flat");
            assert_eq!(optical[at], reflected[at], "no sharp text in transmission");
            assert_ne!(
                optical[at], changed_filter[at],
                "the background stays visible"
            );
        }
    }
    assert_ne!(optical[29 * SIZE + 64], flat[29 * SIZE + 64]);
    assert!(optical.iter().zip(&reflected).any(|(a, b)| a != b));
}

#[test]
fn mismatched_composed_context_falls_back_to_filtered_pixels_in_all_profiles() {
    let sharp = vec![0xffffff; SIZE * SIZE];
    let filtered = background();
    let unrelated = vec![0xff00ff; SIZE * SIZE];
    let bounds = Rect::new(16, 16, 96, 96);
    for mode in gen_system::graphics::Mode::ALL {
        for strength in [0, 85] {
            let mut actual = vec![0; SIZE * SIZE];
            let mut expected = actual.clone();
            for (out, context) in [(&mut actual, true), (&mut expected, false)] {
                let mut c = Canvas::new(out, SIZE, SIZE)
                    .unwrap()
                    .with_graphics_mode(mode);
                if context {
                    c.set_material_backdrop(Some(MaterialBackdrop::composed(
                        Backdrop::Pixels(&sharp),
                        Backdrop::Pixels(&filtered),
                    )));
                }
                c.optical_glass(
                    bounds,
                    Backdrop::Pixels(if context { &unrelated } else { &filtered }),
                    bounds,
                    48,
                    Glass::new(strength, 0x112233, 56).with_roughness(96),
                );
            }
            assert_eq!(actual, expected, "profile={mode:?} refraction={strength}");
        }
    }
}
#[test]
fn slider_mapping_round_trips_every_level_and_tolerates_endpoint_quantization() {
    use layout::appearance::{TRACK, strength, thumb};
    for level in 0..=100 {
        let r = thumb(level);
        assert_eq!(strength(r.x + r.w / 2), level);
    }
    assert_eq!(strength(TRACK.x + 1), 0);
    assert_eq!(strength(TRACK.x + TRACK.w - 1), 100);
    assert_eq!(strength(i32::MIN), 0);
    assert_eq!(strength(i32::MAX), 100);
}
fn background() -> Vec<u32> {
    (0..SIZE * SIZE)
        .map(|i| {
            let (x, y) = (i % SIZE, i / SIZE);
            ((x * 2) << 16 | (y * 2) << 8 | if (x / 5 + y / 5) % 2 == 0 { 220 } else { 40 }) as u32
        })
        .collect()
}
fn render(strength: u8) -> Vec<u32> {
    let source = background();
    let mut pixels = source.clone();
    let bounds = Rect::new(16, 16, 96, 96);
    Canvas::new(&mut pixels, SIZE, SIZE).unwrap().optical_glass(
        bounds,
        Backdrop::Pixels(&source),
        bounds,
        48,
        Glass::new(strength, 0x112233, 80),
    );
    pixels
}

#[test]
fn refraction_changes_the_rim_keeps_the_center_flat_and_zero_matches_the_legacy_material() {
    let flat = render(0);
    let optical = render(90);
    let source = background();
    let mut legacy = source.clone();
    let bounds = Rect::new(16, 16, 96, 96);
    let mut c = Canvas::new(&mut legacy, SIZE, SIZE).unwrap();
    c.surface(bounds, Backdrop::Pixels(&source), bounds, 48);
    c.round_rect(bounds, 48, 0x112233, 80);
    assert_eq!(flat, legacy);
    assert_eq!(optical[64 * SIZE + 64], flat[64 * SIZE + 64]);
    assert_ne!(
        optical[29 * SIZE + 64],
        flat[29 * SIZE + 64],
        "the refractive crown extends beyond the former 12-pixel limit"
    );
    for y in 48..80 {
        for x in 48..80 {
            assert_eq!(
                optical[y * SIZE + x],
                flat[y * SIZE + x],
                "flat centre ({x},{y})"
            );
        }
    }
    assert!(optical.iter().zip(&flat).filter(|(a, b)| a != b).count() > 1000);
    for y in 0..SIZE {
        for x in 0..SIZE {
            if !bounds.contains(x as i32, y as i32) {
                assert_eq!(optical[y * SIZE + x], source[y * SIZE + x]);
            }
        }
    }
}

#[test]
fn software_sampling_clamps_source_edges_and_respects_clip_offset_and_opacity() {
    let source = background();
    let clip = Rect::new(7, 4, 52, 47);
    let mut pixels = vec![0x123456; SIZE * SIZE + 2];
    for crop in [
        Rect::new(-80, -40, 96, 96),
        Rect::new(i32::MAX, i32::MIN, 96, 96),
    ] {
        let mut c = Canvas::new(&mut pixels[1..SIZE * SIZE + 1], SIZE, SIZE).unwrap();
        c.set_clip(clip);
        c.offset_x = -25;
        c.offset_y = -30;
        c.opacity = 117;
        c.optical_glass(
            Rect::new(16, 16, 96, 96),
            Backdrop::Pixels(&source),
            crop,
            48,
            Glass::new(100, 0, 0),
        );
        assert_eq!(
            (c.clip(), c.offset_x, c.offset_y, c.opacity),
            (clip, -25, -30, 117)
        );
    }
    assert_eq!(pixels[0], 0x123456);
    assert_eq!(pixels[SIZE * SIZE + 1], 0x123456);
    for (i, pixel) in pixels[1..SIZE * SIZE + 1].iter().enumerate() {
        if !clip.contains((i % SIZE) as i32, (i / SIZE) as i32) {
            assert_eq!(*pixel, 0x123456);
        }
    }
    let before = pixels.clone();
    let mut c = Canvas::new(&mut pixels[1..SIZE * SIZE + 1], SIZE, SIZE).unwrap();
    c.optical_glass(
        Rect::new(0, 0, 96, 96),
        Backdrop::Pixels(&source[..15]),
        Rect::new(0, 0, 96, 96),
        48,
        Glass::new(100, 0, 0),
    );
    assert_eq!(pixels, before);
    let mut c = Canvas::new(&mut pixels[1..SIZE * SIZE + 1], SIZE, SIZE).unwrap();
    c.opacity = 0;
    c.optical_glass(
        Rect::new(0, 0, 96, 96),
        Backdrop::Pixels(&source),
        Rect::new(0, 0, 96, 96),
        48,
        Glass::new(100, 0, 0),
    );
    assert_eq!(pixels, before);
}

#[test]
fn gpu_material_is_one_bounded_draw_without_an_additional_pass() {
    let mut arena = [Command::EMPTY; 1];
    let mut frame = SceneFrame::new(&mut arena, 1);
    let bounds = Rect::new(12, 18, 64, 64);
    let mut c = Canvas::recording(&mut frame, SIZE, SIZE).unwrap();
    c.opacity = 120;
    c.optical_glass(
        bounds,
        Backdrop::Texture(ImageId::FROST),
        bounds,
        32,
        Glass::new(45, 0x123456, 80),
    );
    let [Command::Draw(draw)] = frame.commands().unwrap() else {
        panic!("one optical draw")
    };
    assert_eq!(draw.primitive, Primitive::Glass);
    assert_eq!(draw.image, ImageId::FROST);
    assert_eq!(draw.alpha, 120);
    assert_eq!(draw.parameters[3], 45);
    assert_eq!(draw.parameters[2], 16 * 256);
    assert_eq!(draw.parameters[1], 16 * 512 * 45 / 100);
}

#[test]
fn contrast_and_folder_miniatures_do_not_run_optics_and_the_mark_stays_crisp() {
    use gen_ui::app_icons::{self, Appearance, Identity};
    for (size, contrast, expected) in [(64, false, true), (64, true, false), (18, false, false)] {
        let mut arena = [Command::EMPTY; 256];
        let mut frame = SceneFrame::new(&mut arena, 1);
        app_icons::draw_on(
            &mut Canvas::recording(&mut frame, SIZE, SIZE).unwrap(),
            Rect::new(16, 16, size, size),
            Identity::resolve(gen_desktop::catalog::AppId::Camera, 0),
            Appearance {
                refraction: 90,
                high_contrast: contrast,
                ..Appearance::default()
            },
            Some(Backdrop::Texture(ImageId::FROST)),
        );
        let commands = frame.commands().unwrap();
        let optical = commands
            .iter()
            .position(|c| matches!(c, Command::Draw(d) if d.primitive == Primitive::Glass));
        assert_eq!(optical.is_some(), expected);
        if let Some(i) = optical {
            assert!(
                commands[i + 1..]
                    .iter()
                    .all(|c| !matches!(c, Command::Draw(d) if d.primitive == Primitive::Glass))
            );
        }
    }
}

#[test]
fn slider_keeps_capture_updates_live_and_rebuilds_the_backdrop_only_on_release() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.open(Modal::Preferences, 1000);
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 1400);
    let blurs = renderer.stats().backdrop_blurs;
    let track_y = layout::appearance::TRACK.y;
    ui.pointer(52, track_y, Phase::Down, &shell, 1410);
    assert_eq!(ui.desktop().glass_refraction(), 0);
    for (i, x) in [128, 240, 360, 428].into_iter().enumerate() {
        let time = 1420 + i as u64 * 20;
        // Leaving the track vertically must not lose the horizontal capture.
        ui.pointer(x, track_y - 30, Phase::Move, &shell, time);
        assert_eq!(
            ui.desktop().glass_refraction(),
            layout::appearance::strength(x)
        );
        assert!(ui.interacting());
        renderer.render(&mut pixels, &mut ui, &shell, time);
        assert_eq!(renderer.stats().backdrop_blurs, blurs);
    }
    ui.pointer(428, track_y - 30, Phase::Up, &shell, 1520);
    renderer.render(&mut pixels, &mut ui, &shell, 1520);
    assert_eq!(ui.desktop().glass_refraction(), 100);
    assert_eq!(ui.modal(), Some(Modal::Preferences));
    assert_eq!(renderer.stats().backdrop_blurs, blurs + 1);
    assert!(!ui.interacting());
    ui.pointer(52, track_y, Phase::Down, &shell, 1540);
    ui.pointer(-1, track_y, Phase::Move, &shell, 1550);
    assert!(!ui.interacting());
    ui.activate(Action::Refraction(45), 1600);
    for (i, (level, _)) in gen_desktop::appearance::REFRACTION_PRESETS
        .iter()
        .enumerate()
    {
        let r = layout::appearance::preset(i);
        ui.pointer(r.x + 22, r.y + 22, Phase::Down, &shell, 1700);
        ui.pointer(r.x + 22, r.y + 22, Phase::Up, &shell, 1720);
        assert_eq!(ui.desktop().glass_refraction(), *level);
    }
}

#[test]
fn grabbing_the_legacy_refraction_thumb_does_not_change_the_value_or_rebuild_the_source() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.open(Modal::Preferences, 1000);
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 1400);
    let before = ui.desktop().appearance();
    let filters = renderer.stats().backdrop_blurs;
    let slider = layout::appearance::slider();
    let (x, y) = (slider.x(before.glass.refraction()) + 9, slider.track.y);
    ui.pointer(x, y, Phase::Down, &shell, 1420);
    renderer.render(&mut pixels, &mut ui, &shell, 1420);
    assert_eq!(ui.desktop().appearance(), before);
    ui.pointer(x, y, Phase::Up, &shell, 1440);
    renderer.render(&mut pixels, &mut ui, &shell, 1440);
    assert_eq!(ui.desktop().appearance(), before);
    assert_eq!(renderer.stats().backdrop_blurs, filters);
}
