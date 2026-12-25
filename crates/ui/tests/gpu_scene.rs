use gen_graphics::{Command, ImageId, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_ui::{Screen, UiState, gpu_scene::SceneRenderer};

#[test]
fn widget_values_update_while_the_workspace_is_partially_visible() {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = UiState::new();
    let mut renderer = SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    ui.pointer(100, 600, gen_ui::Phase::Down, &shell, 2900);
    ui.pointer(260, 600, gen_ui::Phase::Move, &shell, 2950);
    let mut frame = SceneFrame::new(&mut arena, 1);
    renderer.render(&mut frame, &mut ui, &shell, 2950, 4);
    let first = frame.commands().unwrap().to_vec();
    let geometry = ui.launcher_layout(2950);
    let mut frame = SceneFrame::new(&mut arena, 1);
    renderer.render(&mut frame, &mut ui, &shell, 3050, 4);
    assert_eq!(ui.launcher_layout(3050), geometry);
    assert_ne!(
        first,
        frame.commands().unwrap(),
        "the visible widget value must expire even during a held gesture"
    );
    assert!(
        !frame
            .commands()
            .unwrap()
            .iter()
            .any(|c| matches!(c, Command::Blur { .. })),
        "a value update reuses the filtered wallpaper"
    );
}

#[test]
fn native_window_owns_its_base_but_transition_and_control_backgrounds_remain() {
    use gen_app_contract::{AppId, scene::AppScene};
    use gen_graphics::Primitive;
    use gen_ui::{Action, Modal};
    let shell = Shell::new();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    for origin in [Screen::Home, Screen::Applications, Screen::Widgets] {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.navigate(origin, 0);
        ui.activate(Action::Launch(AppId::Notes), 1000);
        ui.show_application(AppId::Notes, AppScene::default(), 1000);
        let mut renderer = SceneRenderer::default();
        for (now, background) in [(1100, true), (1600, false)] {
            let mut frame = SceneFrame::new(&mut arena, 1);
            renderer.render(&mut frame, &mut ui, &shell, now, 4);
            let commands = frame.commands().unwrap();
            let begin = commands
                .iter()
                .rposition(|c| {
                    matches!(
                        c,
                        Command::Begin {
                            target: ImageId::OUTPUT,
                            ..
                        }
                    )
                })
                .unwrap();
            let output = &commands[begin + 1..];
            assert_eq!(
                output
                    .iter()
                    .any(|c| matches!(c, Command::Draw(d) if d.primitive == Primitive::Backdrop)),
                background
            );
            if !background {
                let Command::Draw(base) = output[0] else {
                    panic!("missing native window base")
                };
                assert_eq!(base.primitive, Primitive::Rounded);
                assert_eq!(
                    base.image,
                    ImageId::default(),
                    "the opaque base needs no texture"
                );
                assert_ne!(
                    base.top, base.bottom,
                    "the common window keeps its neutral gradient"
                );
                assert_eq!(base.bounds, gen_ui::layout::CANVAS);
                assert_eq!(base.alpha, 255);
                assert_eq!(base.parameters, [0; 6]);
            }
        }
        ui.open(Modal::Controls, 2000);
        for now in [2000, 2020, 2200, 2400] {
            let mut frame = SceneFrame::new(&mut arena, 1);
            renderer.render(&mut frame, &mut ui, &shell, now, 4);
            let commands = frame.commands().unwrap();
            assert_private_controls_sources(commands, now == 2000);
            if now == 2400 {
                assert!(commands.iter().any(|c| matches!(
                    c,
                    Command::Draw(d) if d.primitive == Primitive::Glass
                )));
            }
        }
    }
}

fn assert_private_controls_sources(commands: &[Command], cold: bool) {
    use gen_graphics::Primitive;
    let output = commands
        .iter()
        .rposition(|c| {
            matches!(
                c,
                Command::Begin {
                    target: ImageId::OUTPUT,
                    ..
                }
            )
        })
        .unwrap();
    assert_eq!(
        commands
            .iter()
            .filter(|c| matches!(
                c,
                Command::Blur {
                    source: ImageId::SCENE,
                    target: ImageId::MODAL,
                    ..
                }
            ))
            .count(),
        usize::from(cold)
    );
    assert!(
        commands[output + 1..].iter().any(|c| matches!(c,
            Command::Draw(d) if d.primitive == Primitive::Image && d.image == ImageId::SCENE
        )),
        "the output starts from the retained native scene"
    );
    assert!(
        !commands[output + 1..].iter().any(|c| matches!(c,
            Command::Draw(d) if d.primitive == Primitive::Backdrop
        )),
        "the public wallpaper must not replace a covered application"
    );
    for command in &commands[output + 1..] {
        if let Command::Draw(d) = command
            && d.primitive == Primitive::Glass
        {
            assert_eq!(d.image, ImageId::SCENE);
            assert_eq!(gen_graphics::glass::filtered_source(d), ImageId::MODAL);
            assert_eq!(d.parameters[5] & 255, 255, "never transmit sharp app text");
        }
    }
    assert!(commands.len() < MAX_COMMANDS);
}

#[test]
fn controls_private_sources_follow_profiles_and_retire_before_return_or_lock() {
    use gen_app_contract::{AppId, scene::AppScene};
    use gen_system::graphics::Mode;
    use gen_ui::{Action, Modal};
    let shell = Shell::new();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    for mode in Mode::ALL {
        for high_contrast in [false, true] {
            let mut ui = UiState::new();
            ui.sync_applications(&shell);
            ui.activate(Action::GraphicsMode(mode), 0);
            if high_contrast {
                ui.activate(Action::Contrast, 0);
            }
            ui.activate(Action::Launch(AppId::Notes), 10);
            ui.show_application(AppId::Notes, AppScene::default(), 10);
            let mut renderer = SceneRenderer::default();
            // Opening Controls before the app's launch animation ends must
            // still record the panel, rather than taking the window early exit.
            renderer.render(&mut SceneFrame::new(&mut arena, 1), &mut ui, &shell, 60, 4);
            ui.open(Modal::Controls, 80);
            for now in [80, 100, 180, 280, 480] {
                let mut frame = SceneFrame::new(&mut arena, 1);
                renderer
                    .prepare(&mut frame, &mut ui, &shell, now, 4)
                    .unwrap()
                    .commit(&mut renderer, &mut ui);
                let commands = frame.commands().unwrap();
                let filtered: Vec<_> = commands
                    .iter()
                    .filter(|c| {
                        matches!(
                            c,
                            Command::Blur {
                                target: ImageId::MODAL,
                                ..
                            }
                        )
                    })
                    .collect();
                assert_eq!(filtered.len(), usize::from(now == 80));
                if let Some(Command::Blur {
                    source,
                    radius,
                    divisor,
                    ..
                }) = filtered.first()
                {
                    let fallback = mode == Mode::Low || high_contrast;
                    assert_eq!(
                        *source,
                        if fallback {
                            ImageId::WALLPAPER
                        } else {
                            ImageId::SCENE
                        }
                    );
                    assert_eq!(*radius, if fallback { 0 } else { mode.blur_radius(16) });
                    assert_eq!(
                        *divisor,
                        match mode {
                            Mode::Maximum => 4,
                            Mode::Balanced => 8,
                            Mode::Low => 16,
                        }
                    );
                }
                if ui.progress(now) > 0 {
                    assert!(
                        commands.iter().any(|c| matches!(c,
                            Command::Draw(d) if d.image == ImageId::MODAL
                        )),
                        "the covered window transitions to its filtered endpoint: {mode:?} at {now}"
                    );
                }
            }
            ui.close(600);
            renderer.render(
                &mut SceneFrame::new(&mut arena, 1),
                &mut ui,
                &shell,
                1000,
                4,
            );
            assert_eq!(ui.modal(), Some(Modal::Application(AppId::Notes)));
            let mut frame = SceneFrame::new(&mut arena, 2);
            ui.open(Modal::Controls, 1100);
            renderer
                .prepare(&mut frame, &mut ui, &shell, 1400, 4)
                .unwrap()
                .commit(&mut renderer, &mut ui);
            ui.lock_prompt(1500);
            for _ in 0..2 {
                let mut frame = SceneFrame::new(&mut arena, 2);
                let _busy = renderer
                    .prepare(&mut frame, &mut ui, &shell, 1520, 4)
                    .unwrap();
                for image in [
                    ImageId::SCENE,
                    ImageId::MODAL,
                    ImageId::BLUR_SCRATCH,
                    ImageId(9),
                ] {
                    assert!(frame.commands().unwrap().contains(&Command::Begin {
                        target: image,
                        clear: 0
                    }));
                }
                // A rejected submission must retain all mandatory erasures.
            }
        }
    }
}

#[test]
fn morphing_workspaces_do_not_rebuild_full_page_textures_and_lock_clears_private_owners() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut renderer = SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    renderer.render(&mut SceneFrame::new(&mut arena, 1), &mut ui, &shell, 0, 4);
    ui.navigate(Screen::Applications, 1000);
    for now in [1020, 1040, 1060, 1200, 1400] {
        let mut frame = SceneFrame::new(&mut arena, 1);
        renderer.render(&mut frame, &mut ui, &shell, now, 4);
        let commands = frame.commands().unwrap();
        assert!(!commands.iter().any(|c| matches!(
            c,
            Command::Blur { .. }
                | Command::Begin {
                    target: ImageId(9..=14),
                    ..
                }
        )));
        assert!(commands.len() < MAX_COMMANDS);
    }
    ui.clear_private_view(1600);
    ui.open(gen_ui::Modal::Unlock, 1600);
    let mut frame = SceneFrame::new(&mut arena, 2);
    renderer.render(&mut frame, &mut ui, &shell, 1700, 4);
    for id in 9..=14 {
        assert!(
            frame
                .commands()
                .unwrap()
                .iter()
                .any(|c| matches!(c,Command::Begin{target,clear:0} if *target==ImageId(id))),
            "private slot {id}"
        );
    }
}

#[test]
fn service_updates_do_not_cancel_a_horizontal_gesture() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.pointer(400, 400, gen_ui::Phase::Down, &shell, 1000);
    ui.pointer(260, 400, gen_ui::Phase::Move, &shell, 1060);
    let offset = ui.page_offset(1060);
    assert_ne!(offset, 0);
    ui.system_changed();
    ui.notify("État actualisé.", 1070);
    assert_eq!(ui.page_offset(1070), offset);
    ui.pointer(80, 400, gen_ui::Phase::Up, &shell, 1130);
    assert_eq!(ui.screen(), Screen::Applications);
}

#[test]
fn all_font_densities_have_bounded_glyph_rectangles() {
    for width in [480, 1440, 2160] {
        let atlas = gen_ui::gpu_assets::FontAtlas::for_width(width, 480);
        gen_graphics::alpha::Runs::new(atlas.pixels, atlas.width as usize * atlas.height as usize)
            .expect("validated compressed atlas");
        for i in 0..2000 {
            if let Some(r) = atlas.glyph(i) {
                assert!(r.x >= 0 && r.y >= 0 && r.w >= 0 && r.h >= 0);
                assert!(r.x + r.w <= atlas.width as i32 && r.y + r.h <= atlas.height as i32);
            }
        }
    }
}

#[test]
fn every_horizontal_endpoint_uses_the_same_bounds_for_application_hits() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.navigate(Screen::Applications, 0);
    let l = ui.launcher_layout(600);
    for (i, app) in gen_app_contract::AppId::ALL.into_iter().enumerate() {
        let r = l.app(i, 0);
        assert_eq!(r, gen_ui::layout::app_grid(i));
        assert_eq!(
            gen_ui::layout::hit_at(&ui, &shell, r.x + r.w / 2, r.y + r.h / 2, 600),
            Some(gen_ui::Action::Launch(app))
        );
    }
    let mut renderer = SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut arena, 1);
    renderer.render(&mut frame, &mut ui, &shell, 600, 4);
    assert!(
        frame
            .commands()
            .unwrap()
            .iter()
            .any(|c| matches!(c,Command::Draw(d) if d.primitive==gen_graphics::Primitive::Glyph))
    );
}

#[test]
fn continuous_composition_uses_bounded_glyphs_without_extra_full_screen_surfaces() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut renderer = SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    ui.pointer(400, 600, gen_ui::Phase::Down, &shell, 1000);
    for step in 0..=24 {
        let now = 1020 + step * 10;
        ui.pointer(
            400 - step as i32 * 10,
            600,
            gen_ui::Phase::Move,
            &shell,
            now,
        );
        let mut frame = SceneFrame::new(&mut arena, 1);
        renderer.render(&mut frame, &mut ui, &shell, now, 4);
        let commands = frame.commands().unwrap();
        assert!(!commands.iter().any(|c| matches!(
            c,
            Command::Begin {
                target: ImageId(9..=14),
                ..
            }
        )));
        for c in commands {
            if let Command::Draw(d) = c {
                assert!(
                    gen_graphics::instance::Instance::new(
                        *d,
                        &gen_ui::gpu_assets::FontAtlas::for_width(480, 480).mapping()
                    )
                    .is_ok()
                );
            }
        }
    }
}

#[test]
fn wallpaper_swipes_and_controls_share_one_bounded_composition_primitive() {
    use gen_graphics::{Primitive, instance::Instance};
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut renderer = SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    for (i, command) in ["ui home", "ui apps", "ui widgets", "ui controls"]
        .into_iter()
        .enumerate()
    {
        let now = 1000 * (i as u64 + 1);
        ui.command(command, now);
        for delta in [20, 100, 200, 400] {
            let mut frame = SceneFrame::new(&mut arena, 1);
            renderer.render(&mut frame, &mut ui, &shell, now + delta, 4);
            let mut target = ImageId::OUTPUT;
            let mut output_backdrops = 0;
            if command == "ui controls" {
                assert_public_controls_sources(frame.commands().unwrap(), false);
            }
            for cmd in frame.commands().unwrap() {
                match cmd {
                    Command::Begin { target: next, .. } => target = *next,
                    Command::Draw(draw) if draw.primitive == Primitive::Backdrop => {
                        assert!(Instance::new(*draw, &Default::default()).is_ok());
                        assert!(!matches!(target, ImageId::WALLPAPER | ImageId::FROST));
                        output_backdrops += usize::from(target == ImageId::OUTPUT);
                    }
                    _ => {}
                }
            }
            assert!(
                output_backdrops <= 1,
                "duplicate full-screen wallpaper work"
            );
        }
    }
    // A cold Controls frame may build the public frost and wipe private owners,
    // but its glass must never read those private owners, even at progress zero.
    let mut ui = UiState::new();
    let mut renderer = SceneRenderer::default();
    ui.open(gen_ui::Modal::Controls, 0);
    for now in [0, 20, 100, 400] {
        let mut frame = SceneFrame::new(&mut arena, 1);
        renderer.render(&mut frame, &mut ui, &shell, now, 4);
        assert_public_controls_sources(frame.commands().unwrap(), now == 0);
    }
}

fn assert_public_controls_sources(commands: &[Command], cold: bool) {
    let mut blurs = 0;
    for command in commands {
        match command {
            Command::Draw(draw) if draw.primitive == gen_graphics::Primitive::Glass => {
                assert_eq!(draw.image, ImageId::WALLPAPER);
                assert_eq!(gen_graphics::glass::filtered_source(draw), ImageId::FROST);
            }
            Command::Blur { source, target, .. } => {
                assert_eq!((*source, *target), (ImageId::WALLPAPER, ImageId::FROST));
                blurs += 1;
            }
            _ => {}
        }
    }
    assert_eq!(blurs, usize::from(cold));
    assert!(commands.len() < MAX_COMMANDS);
}

#[test]
fn every_privacy_route_fits_the_native_command_budget() {
    use gen_desktop::catalog::AppId;
    use gen_ui::Action;
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut renderer = SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    for (i, action) in [
        Action::Navigate(Screen::Privacy),
        Action::InspectApp(AppId::Atlas),
        Action::InspectPermission(AppId::Atlas, gen_policy::Resource::Microphone),
        Action::PrivacySystem,
    ]
    .into_iter()
    .enumerate()
    {
        let now = i as u64 * 1000;
        ui.activate(action, now);
        for elapsed in [0, 120, 300] {
            let mut frame = SceneFrame::new(&mut arena, 1);
            renderer.render(&mut frame, &mut ui, &shell, now + elapsed, 4);
            assert!(
                frame.commands().is_ok(),
                "privacy route overflowed the GPU arena"
            );
        }
    }
}
