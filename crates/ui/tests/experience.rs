use gen_desktop::catalog::{AppId, Control};
use gen_graphics::{Command, ImageId, MAX_COMMANDS, Primitive, SceneFrame};
use gen_hal::status::DeviceStatus;
use gen_shell::Shell;
use gen_ui::{
    Action, CACHE_PIXELS, Canvas, FrameDamage, PIXELS, Phase, Renderer, Screen, Scroll, UiState,
    composition::BackdropStyle, effects, layout,
};

#[test]
fn default_header_order_and_four_column_hit_regions_match_the_catalog() {
    let s = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&s);
    assert_eq!(
        ui.desktop().shortcuts(),
        &[
            Some(Control::Wifi),
            Some(Control::Camera),
            Some(Control::Microphone),
            Some(Control::Location),
            Some(Control::Settings)
        ]
    );
    ui.navigate(Screen::Applications, 0);
    for (i, app) in AppId::ALL.into_iter().enumerate() {
        let r = layout::app_grid(i);
        assert_eq!(r.w, 60);
        if i < 4 {
            assert_eq!(r.y, layout::APPS_VIEWPORT.y);
        }
        assert_eq!(
            layout::hit_at(&ui, &s, r.x + 30, r.y + 30, 500),
            Some(Action::Launch(app))
        );
    }
    assert_eq!(layout::hit(&ui, &s, 78, layout::APPS_VIEWPORT.y - 1), None);
}

#[test]
fn page_effects_have_exact_endpoints_and_progress_through_the_whole_distance() {
    for fraction in 0..=4 {
        let widgets = BackdropStyle::page(1024 - fraction * 256);
        let apps = BackdropStyle::page(1024 + fraction * 256);
        assert_eq!(widgets.darkness, fraction as u16 * 300 / 4);
        assert_eq!(widgets.blur, 0);
        assert_eq!(apps.darkness, 0);
        assert_eq!(apps.blur, fraction as u16 * 256);
        for base in [widgets, apps] {
            assert_eq!(base.controls(0), base);
            let mut previous = base;
            for progress in [256, 512, 768, 1024] {
                let shade = base.controls(progress);
                assert!(shade.darkness > previous.darkness && shade.darkness <= 450);
                assert!(shade.alpha() > previous.alpha());
                assert!(shade.blur >= previous.blur && shade.blur <= 1024);
                assert!(u32::from(shade.alpha()) < 450 * 256 / 1000);
                previous = shade;
            }
            assert_eq!(base.controls(1024).darkness, 450);
            assert_eq!(base.controls(1024).blur, 1024);
        }
    }
}

#[test]
fn returning_and_canceling_swipes_keep_the_same_background_position() {
    let shell = Shell::new();
    for (start_screen, start, end) in [
        (Screen::Home, 30, 350),
        (Screen::Home, 450, 130),
        (Screen::Widgets, 450, 130),
        (Screen::Applications, 30, 350),
    ] {
        for cancel in [false, true] {
            let mut ui = UiState::new();
            ui.navigate(start_screen, 0);
            ui.pointer(start, 600, Phase::Down, &shell, 500);
            ui.pointer(end, 600, Phase::Move, &shell, 550);
            let position = ui.page_position(550);
            ui.pointer(
                end,
                600,
                if cancel { Phase::Cancel } else { Phase::Up },
                &shell,
                560,
            );
            assert_eq!(ui.page_position(560), position);
            if cancel {
                // An orphan release after lost input must not snap the return animation.
                ui.pointer(end, 600, Phase::Up, &shell, 561);
                assert!((ui.page_position(561) - position).abs() < 20);
                assert_eq!(ui.screen(), start_screen);
            }
            assert_eq!(ui.page_offset(800), 0);
        }
    }
    let mut ui = UiState::new();
    ui.pointer(240, 600, Phase::Down, &shell, 0);
    ui.pointer(280, 600, Phase::Move, &shell, 200);
    let position = ui.page_position(200);
    ui.pointer(280, 600, Phase::Up, &shell, 220);
    assert_eq!(ui.page_position(220), position);
    assert_eq!(ui.page_position(460), 1024);
}

#[test]
fn app_background_is_filtered_without_dim_or_tint_and_never_reblurred_per_frame() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut cache = vec![0; CACHE_PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    let mut pixels = vec![0; PIXELS];
    let mut raw = vec![0; PIXELS];
    let mut blurred = vec![0; PIXELS];
    effects::wallpaper(&mut raw);
    effects::blur(
        &raw,
        &mut blurred,
        &mut vec![0; effects::SMALL_PIXELS],
        &mut vec![0; effects::SMALL_PIXELS],
    );
    renderer.render(&mut pixels, &mut ui, &shell, 0);
    let sample = 600 * 480 + 100;
    assert_eq!(pixels[sample], raw[sample]);
    ui.navigate(Screen::Applications, 100);
    for now in (100..=340).step_by(16) {
        renderer.render(&mut pixels, &mut ui, &shell, now);
    }
    renderer.render(&mut pixels, &mut ui, &shell, 340);
    let offset = ui.wallpaper_offset(340);
    assert_eq!((offset.x, offset.y), (18, 6));
    let source = (600 + offset.y as usize) * gen_ui::WIDTH + 100 + offset.x as usize;
    assert_eq!(pixels[sample], blurred[source]);
    assert_eq!(renderer.stats().backdrop_blurs, 1);
}

#[test]
fn controls_backdrop_evolves_continuously_without_a_clipped_sheet_or_an_extra_blur() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 0);
    let sharp = renderer.wallpaper_pixels().to_vec();
    let mut frost = vec![0; PIXELS];
    effects::blur(
        renderer.wallpaper_pixels(),
        &mut frost,
        &mut vec![0; effects::SMALL_PIXELS],
        &mut vec![0; effects::SMALL_PIXELS],
    );
    let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    gpu.render(&mut SceneFrame::new(&mut arena, 1), &mut ui, &shell, 0, 4);
    let gpu_blurs = gpu.blurs;
    ui.pointer(120, 30, Phase::Down, &shell, 10);
    let luminance = |p: u32| ((p >> 16) & 255) + ((p >> 8) & 255) + (p & 255);
    let mut previous = u32::MAX;
    let full = gen_ui::HEIGHT as i32 - layout::HEADER_HEIGHT;
    for quarter in 1..=4 {
        let extent = full * quarter / 4;
        let now = 20 + quarter as u64 * 20;
        ui.pointer(120, 30 + extent, Phase::Move, &shell, now);
        renderer.render(&mut pixels, &mut ui, &shell, now);
        let probe = 70 * gen_ui::WIDTH + 4;
        let sample = luminance(pixels[probe]);
        assert!(
            sample < previous,
            "opacity must keep increasing until the end"
        );
        previous = sample;
        let edge = layout::HEADER_HEIGHT + extent;
        let mut frame = SceneFrame::new(&mut arena, 1);
        gpu.render(&mut frame, &mut ui, &shell, now, 4);
        let commands = frame
            .commands()
            .expect("Controls stays within the GPU command budget");
        assert!(
            !commands.iter().any(|command| matches!(
                command,
                Command::Begin {
                    target: ImageId::SCENE | ImageId::MODAL,
                    ..
                } | Command::Blur {
                    source: ImageId::SCENE,
                    ..
                }
            )),
            "Controls must not capture the private page into a stationary backdrop"
        );
        let backdrops: Vec<_> = commands
            .iter()
            .filter_map(|command| match command {
                Command::Draw(draw) if draw.primitive == Primitive::Backdrop => Some(draw),
                _ => None,
            })
            .collect();
        assert_eq!(
            backdrops.len(),
            1,
            "one shared background, no moving sheet edge"
        );
        let backdrop = backdrops[0];
        assert_eq!(backdrop.image, ImageId::WALLPAPER);
        assert_eq!(backdrop.source, layout::CANVAS);
        assert_eq!(backdrop.bounds, layout::CANVAS);
        assert_eq!(backdrop.clip, layout::CANVAS);
        assert_eq!(backdrop.alpha, 255);
        assert_eq!(
            backdrop.parameters[0],
            (ui.progress(now) * 255 / 1024) as i32
        );
        assert_eq!(
            backdrop.parameters[1],
            i32::from(BackdropStyle::default().controls(ui.progress(now)).alpha())
        );
        let expected = |sample: usize| {
            gen_graphics::cpu::blend(
                gen_graphics::cpu::blend(
                    sharp[sample],
                    frost[sample],
                    backdrop.parameters[0] as u8,
                ),
                0,
                backdrop.parameters[1] as u8,
            )
        };
        assert_eq!(
            pixels[probe],
            expected(probe),
            "CPU pixels obey the GPU backdrop parameters"
        );
        if edge < gen_ui::HEIGHT as i32 {
            for x in [0, gen_ui::WIDTH - 1] {
                for y in [edge - 1, edge] {
                    let sample = y as usize * gen_ui::WIDTH + x;
                    assert_eq!(
                        pixels[sample],
                        expected(sample),
                        "the old sheet boundary has no seam"
                    );
                }
            }
        }
        assert_eq!(renderer.stats().backdrop_blurs, 1);
        assert_eq!(gpu.blurs, gpu_blurs);
    }
}

#[test]
fn scroll_is_bounded_inertial_and_can_stop_immediately_on_new_input() {
    let max = layout::apps_scroll_max(120);
    assert!(max > 2000);
    let mut scroll = Scroll::new();
    scroll.begin(600, 0);
    scroll.track(300, 50, max);
    assert_eq!(scroll.offset(), 300);
    scroll.release(60, false, false, max);
    let mut previous = 300;
    for now in (60..=260).step_by(10) {
        scroll.advance(now, max);
        assert!(scroll.offset() >= previous && scroll.offset() <= 480);
        let visible = layout::visible_apps(120, scroll.offset());
        let bounded_rows =
            (layout::APPS_VIEWPORT.h as usize).div_ceil(layout::APP_ROW_HEIGHT as usize) + 1;
        assert!(visible.len() <= bounded_rows * layout::APP_COLUMNS);
        assert!(visible.start > 0 && visible.end <= 120);
        previous = scroll.offset();
    }
    scroll.begin(300, 270);
    let stopped = scroll.offset();
    scroll.advance(300, max);
    assert_eq!(scroll.offset(), stopped);
    scroll.track(i32::MIN, 310, max);
    assert_eq!(scroll.offset(), max);
    scroll.track(i32::MAX, 320, max);
    assert_eq!(scroll.offset(), 0);
    scroll.release(330, true, false, max);
    assert!(!scroll.animating(330));
    assert_eq!(layout::apps_scroll_max(7), 0);
    assert_eq!(layout::visible_apps(0, i32::MAX), 0..0);
}

#[test]
fn vertical_scroll_cannot_turn_into_a_page_swipe_or_app_launch() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.navigate(Screen::Applications, 0);
    ui.pointer(80, 190, Phase::Down, &shell, 300);
    ui.pointer(82, 160, Phase::Move, &shell, 320);
    ui.pointer(420, 155, Phase::Move, &shell, 340);
    assert_eq!(ui.pointer(420, 155, Phase::Up, &shell, 350), None);
    assert_eq!(ui.screen(), Screen::Applications);
    assert_eq!(ui.modal(), None);
    assert_eq!(ui.page_offset(350), 0);
}

#[test]
fn direct_contextual_search_accepts_input_while_its_field_morphs_locally() {
    let shell = Shell::new();
    let audit = shell.policy().audit().len();
    let mut ui = UiState::new();
    let origin = ui.launcher_layout(0).search;
    assert_eq!(ui.activate(Action::Search, 0), None);
    assert!(ui.search_active());
    assert_eq!(ui.search_progress(0), 0);
    assert_eq!(ui.search_layout(0).field, origin);
    assert_eq!(ui.modal(), None);
    assert_eq!(ui.activate(Action::Character('n'), 0), None);
    assert_eq!(ui.query().as_str(), "n");
    let mut previous = 0;
    for now in [40, 80, 120, 180, 240] {
        let progress = ui.search_progress(now);
        assert!(progress > previous && progress <= 1024);
        assert!(ui.search_active());
        previous = progress;
    }
    assert_eq!(previous, 1024);
    assert_eq!(ui.search_layout(240).field.w, 408);
    for ch in "otes".chars() {
        assert_eq!(ui.activate(Action::Character(ch), 800), None);
    }
    assert_eq!(shell.policy().audit().len(), audit);
}

#[test]
fn reduced_motion_has_no_idle_animation_or_search_morph_and_keeps_direct_swiping() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    ui.activate(Action::ReducedMotion, 0);
    renderer.render(&mut pixels, &mut ui, &shell, 0);
    assert!(!ui.needs_frame(100));
    ui.activate(Action::Radial, 100);
    ui.activate(Action::Radial, 101);
    assert_eq!(ui.search_progress(101), 1024);
    assert!(!ui.animating(101));
    ui.close(102);
    ui.pointer(400, 600, Phase::Down, &shell, 200);
    ui.pointer(160, 600, Phase::Move, &shell, 210);
    assert_eq!(ui.page_position(210), 2048);
    ui.pointer(160, 600, Phase::Up, &shell, 220);
    assert_eq!(ui.page_position(220), 2048);
}

#[test]
fn idle_launcher_sleeps_until_clock_or_security_changes() {
    let mut shell = Shell::new();
    let mut ui = UiState::new();
    ui.set_status(DeviceStatus {
        battery_percent: Some(80),
        utc_seconds: Some(59),
        ..DeviceStatus::default()
    });
    ui.activate(Action::Brightness(65), 0);
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    assert_eq!(
        renderer.render_frame(&mut pixels, &mut ui, &shell, 0),
        Some(FrameDamage::Full)
    );
    assert!(!ui.needs_frame(66));
    assert!(!ui.needs_frame(67));
    let before = pixels.clone();
    assert_eq!(
        renderer.render_frame(&mut pixels, &mut ui, &shell, 1500),
        Some(FrameDamage::Full)
    );
    assert!(pixels == before);
    ui.invalidate();
    renderer.render(&mut pixels, &mut ui, &shell, 1500);
    assert!(pixels == before);
    ui.set_status(DeviceStatus {
        battery_percent: Some(80),
        utc_seconds: Some(60),
        ..DeviceStatus::default()
    });
    assert_eq!(
        renderer.render_frame(&mut pixels, &mut ui, &shell, 1510),
        Some(FrameDamage::Full)
    );
    shell.execute("unlock", 2, &mut String::new()).unwrap();
    assert_eq!(
        renderer.render_frame(&mut pixels, &mut ui, &shell, 2000),
        Some(FrameDamage::Full)
    );
    assert_eq!(renderer.stats().backdrop_blurs, 1);
    // The minute clock uses validated device time, not a cosmetic animation clock.
    assert!(gen_ui::typography::width("12:34", gen_ui::Font::Clock) > 150);
}

#[test]
fn native_brightness_replaces_software_dimming_and_capability_loss_redraws() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut memory).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 0);
    let bright = pixels.clone();
    ui.activate(Action::Brightness(35), 0);
    ui.set_native_brightness(true);
    assert_eq!(
        renderer.render_frame(&mut pixels, &mut ui, &shell, 0),
        Some(FrameDamage::Full)
    );
    assert_eq!(bright, pixels);
    ui.set_native_brightness(false);
    assert_eq!(
        renderer.render_frame(&mut pixels, &mut ui, &shell, 0),
        Some(FrameDamage::Full)
    );
    assert_ne!(bright, pixels);
}

#[test]
fn voltage_or_external_power_changes_invalidate_the_cached_header_even_with_an_unchanged_minute() {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = UiState::new();
    ui.set_status(DeviceStatus {
        battery_millivolts: Some(4100),
        utc_seconds: Some(59),
        external_power: Some(false),
        ..DeviceStatus::default()
    });
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    renderer.render_frame(&mut pixels, &mut ui, &shell, 1000);
    let initial = pixels[..gen_ui::WIDTH * 60].to_vec();
    ui.set_status(DeviceStatus {
        battery_millivolts: Some(4200),
        external_power: Some(true),
        ..ui.status()
    });
    assert_eq!(
        renderer.render_frame(&mut pixels, &mut ui, &shell, 1700),
        Some(FrameDamage::Full)
    );
    assert_ne!(&pixels[..gen_ui::WIDTH * 60], &initial);
}

#[test]
fn gradient_primitives_respect_clipping_even_at_extreme_coordinates() {
    let mut pixels = vec![0x123456; 64 * 64 + 1];
    let mut c = Canvas::new(&mut pixels, 64, 64).unwrap();
    c.set_clip(gen_ui::Rect::new(20, 20, 10, 10));
    c.gradient(gen_ui::Rect::new(-10, -10, 100, 100), 30, 0xffffff, 0, 200);
    c.offset_y = i32::MAX;
    c.gradient(gen_ui::Rect::new(0, i32::MIN, 60, 60), 30, 0, 0xffffff, 200);
    for (i, p) in pixels.iter().enumerate() {
        if !(20..30).contains(&(i % 64)) || !(20..30).contains(&(i / 64)) {
            assert_eq!(*p, 0x123456);
        }
    }
}
