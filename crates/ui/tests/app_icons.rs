use gen_app_contract::AppId;
#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_graphics::{Command, ImageId, Primitive, SceneFrame};
use gen_ui::{
    Canvas, Rect,
    app_icons::{self, Appearance, Identity},
};

fn pixels(id: AppId, size: usize, contrast: bool) -> Vec<u32> {
    let mut pixels = vec![0x08111f; size * size];
    let mut c = Canvas::new(&mut pixels, size, size).unwrap();
    app_icons::draw(
        &mut c,
        Rect::new(0, 0, size as i32, size as i32),
        Identity::resolve(id, 0x82c6ba),
        Appearance {
            high_contrast: contrast,
            pressed: false,
            refraction: 0,
        },
    );
    pixels
}

#[test]
fn imported_svg_is_centered_clipped_and_has_a_constant_allocation_free_vector_budget() {
    use gen_app_contract::icons::*;
    let source = format!(
        "<svg viewBox=\"0 0 24 24\" stroke=\"#ff0000\" stroke-width=\"2\"><path d=\"M 2 2 {}\"/></svg>",
        "L 22 22 L 2 2 ".repeat(SEGMENTS / 2)
    );
    let icon = SvgIcon::parse(&source).unwrap();
    assert_eq!(icon.segments().len(), SEGMENTS);
    let mut pixels = vec![0x112233; 96 * 96];
    let (_, counts) = allocations::measure(|| {
        let mut c = Canvas::new(&mut pixels, 96, 96).unwrap();
        c.set_clip(Rect::new(16, 16, 64, 64));
        app_icons::draw_svg(
            &mut c,
            Rect::new(16, 16, 64, 64),
            &icon,
            Appearance::default(),
            None,
        );
    });
    assert_eq!(counts, allocations::Counts::default());
    assert!(
        pixels[48 * 96 + 48] >> 16 > 200,
        "Q8 glyph must cross the icon centre"
    );
    assert_eq!(pixels[0], 0x112233);
    let mut work = Vec::new();
    for size in [18, 64, 128] {
        let mut commands = [Command::EMPTY; 128];
        let mut frame = SceneFrame::new(&mut commands, 1);
        let (_, counts) = allocations::measure(|| {
            let mut c = Canvas::recording(&mut frame, 160, 160).unwrap();
            app_icons::draw_svg(
                &mut c,
                Rect::new(8, 8, size, size),
                &icon,
                Appearance::default(),
                None,
            );
        });
        assert_eq!(counts, allocations::Counts::default());
        let commands = frame.commands().expect("bounded imported vector budget");
        assert!(commands.iter().all(|cmd|matches!(cmd,Command::Draw(d) if !matches!(d.primitive,Primitive::Image|Primitive::Glyph))));
        work.push(commands.len());
    }
    assert_eq!(
        work[1], work[2],
        "resolution must not increase SVG tessellation"
    );
}

#[test]
fn registry_and_renderer_share_builtin_colors_and_each_silhouette_remains_distinct() {
    let manager = gen_shell::Shell::new();
    for (i, id) in AppId::ALL.into_iter().enumerate() {
        let identity = Identity::resolve(id, 0);
        assert_eq!(
            identity,
            Identity::resolve(id, u32::MAX),
            "manifest hints never replace a system mark"
        );
        assert_eq!(id.builtin_icon_color(), Some(identity.accent()));
        assert_eq!(
            manager.applications().get(id).unwrap().manifest.icon_color,
            identity.accent()
        );
        for other in &AppId::ALL[..i] {
            assert_ne!(identity.accent(), Identity::resolve(*other, 0).accent());
            for size in [18, 32, 64] {
                // Grayscale equality catches differentiation by colour alone.
                let grayscale =
                    |p: u32| ((p >> 16 & 255) * 54 + (p >> 8 & 255) * 183 + (p & 255) * 19) / 256;
                let a: Vec<_> = pixels(id, size, true).into_iter().map(grayscale).collect();
                let b: Vec<_> = pixels(*other, size, true)
                    .into_iter()
                    .map(grayscale)
                    .collect();
                assert_ne!(a, b);
            }
        }
    }
}

#[test]
fn installed_emblems_are_stable_use_the_whole_identity_and_sanitize_color_metadata() {
    let a = AppId([0x42; 32]);
    let mut b = a;
    b.0[31] ^= 0x80;
    assert_ne!(pixels(a, 64, false), pixels(b, 64, false));
    assert_eq!(
        Identity::resolve(a, 0xff123456),
        Identity::resolve(a, 0x123456)
    );
    for accent in [0, 0xffffff, u32::MAX] {
        let identity = Identity::resolve(a, accent);
        assert_eq!(identity, Identity::resolve(a, accent));
        assert!(identity.accent() > 0 && identity.accent() <= 0xffffff);
    }
}

#[test]
fn shared_svg_marks_keep_the_flat_container_and_allocate_nothing_in_every_profile() {
    use gen_system::graphics::Mode;
    let side = 128;
    let mut pixels = vec![0x273342; side * side];
    let backdrop = vec![0x273342; side * side];
    let mut reference = vec![0; side * side];
    for mode in Mode::ALL {
        for contrast in [false, true] {
            for pressed in [false, true] {
                for size in [18, 32, 64, 96] {
                    let bounds = Rect::new(8, 8, size, size);
                    // The complete SVG viewport fits in these generous insets.
                    // The rest is the same glass for every app, in all modes.
                    let inside = bounds.inset((size / 8).saturating_sub(1));
                    for (index, id) in AppId::ALL.into_iter().enumerate() {
                        pixels.fill(0x273342);
                        let (_, counts) = allocations::measure(|| {
                            let mut c = Canvas::new(&mut pixels, side, side)
                                .unwrap()
                                .with_graphics_mode(mode);
                            app_icons::draw_on(
                                &mut c,
                                bounds,
                                Identity::resolve(id, 0),
                                Appearance {
                                    pressed,
                                    high_contrast: contrast,
                                    refraction: 85,
                                },
                                Some(gen_ui::Backdrop::Pixels(&backdrop)),
                            );
                        });
                        assert_eq!(counts, allocations::Counts::default());
                        if index == 0 {
                            reference.copy_from_slice(&pixels);
                        } else {
                            for (at, &pixel) in pixels.iter().enumerate() {
                                if !inside.contains((at % side) as i32, (at / side) as i32) {
                                    assert_eq!(
                                        pixel, reference[at],
                                        "the app accent must not recolour its glass"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn every_icon_respects_clipping_canvas_state_and_transparent_composition() {
    for id in AppId::ALL.into_iter().chain([AppId([0x42; 32])]) {
        let mut guarded = vec![0x123456; 96 * 96 + 2];
        let clip = Rect::new(23, 17, 25, 31);
        {
            let mut c = Canvas::new(&mut guarded[1..96 * 96 + 1], 96, 96).unwrap();
            c.set_clip(clip);
            c.offset_x = 5;
            c.offset_y = -3;
            c.opacity = 117;
            app_icons::draw(
                &mut c,
                Rect::new(10, 10, 64, 64),
                Identity::resolve(id, 0),
                Appearance::default(),
            );
            assert_eq!(
                (c.clip(), c.offset_x, c.offset_y, c.opacity),
                (clip, 5, -3, 117)
            );
        }
        for (index, pixel) in guarded[1..96 * 96 + 1].iter().enumerate() {
            if !clip.contains((index % 96) as i32, (index / 96) as i32) {
                assert_eq!(*pixel, 0x123456);
            }
        }
        assert_eq!(guarded[0], 0x123456);
        assert_eq!(guarded[96 * 96 + 1], 0x123456);
        let before = guarded.clone();
        let mut c = Canvas::new(&mut guarded[1..96 * 96 + 1], 96, 96).unwrap();
        c.opacity = 0;
        app_icons::draw(
            &mut c,
            Rect::new(0, 0, 64, 64),
            Identity::resolve(id, 0),
            Appearance::default(),
        );
        assert_eq!(guarded, before);
    }
}

#[test]
fn vector_budget_is_bounded_and_miniatures_skip_decorative_work() {
    for id in AppId::ALL.into_iter().chain([AppId([0x42; 32])]) {
        let mut counts = Vec::new();
        for size in [18, 64, 128] {
            let mut commands = [Command::EMPTY; 96];
            let mut frame = SceneFrame::new(&mut commands, 1);
            let (_, allocations) = allocations::measure(|| {
                // Exercise optional outline work even when the screenshot
                // defaults intentionally choose no drawn border.
                let mut visual = gen_desktop::appearance::Visual::DEFAULT;
                visual.glass = visual.glass.with_border(1);
                let mut c = Canvas::recording(&mut frame, 160, 160)
                    .unwrap()
                    .with_visual(visual, gen_graphics::wallpaper::Offset::default());
                app_icons::draw(
                    &mut c,
                    Rect::new(8, 8, size, size),
                    Identity::resolve(id, 0),
                    Appearance::default(),
                );
            });
            assert_eq!(allocations, allocations::Counts::default());
            let commands = frame.commands().expect("fixed per-icon command budget");
            let shared_resources_only = commands.iter().all(|command| {
                matches!(command, Command::Draw(d)
                    if !matches!(d.primitive, Primitive::Image | Primitive::Layer)
                        && (d.primitive != Primitive::Glyph || d.image == ImageId::FONT))
            });
            assert!(
                shared_resources_only,
                "only public prepared glyphs and the common glass, without layers or blur passes"
            );
            if AppId::ALL.contains(&id) {
                assert!(
                    commands.len() <= 4,
                    "built-in glass + one prepared SVG glyph"
                );
                assert_eq!(
                    commands
                        .iter()
                        .filter(
                            |cmd| matches!(cmd, Command::Draw(d) if d.primitive == Primitive::Glyph)
                        )
                        .count(),
                    1
                );
            }
            eprintln!(
                "app-icon-work app={} size={size} commands={}",
                id.name(),
                commands.len()
            );
            counts.push(commands.len());
        }
        assert!(counts[0] < counts[1]);
        assert_eq!(
            counts[1], counts[2],
            "higher definition does not increase vector work"
        );
    }
    let mut pixels = vec![0x112233; 64 * 64];
    let mut c = Canvas::new(&mut pixels, 64, 64).unwrap();
    for bounds in [
        Rect::new(i32::MAX, i32::MIN, 64, 64),
        Rect::new(0, 0, i32::MAX, i32::MAX),
        Rect::new(0, 0, -1, 64),
    ] {
        app_icons::draw(
            &mut c,
            bounds,
            Identity::resolve(AppId::Camera, 0),
            Appearance::default(),
        );
    }
    assert!(pixels.iter().all(|p| *p == 0x112233));
}
