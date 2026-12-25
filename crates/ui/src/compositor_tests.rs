use super::*;
use alloc::vec;
use gen_app_contract::{AppError, Resource, scene::AppEvent, tasks::TaskIntent};
use gen_builtin_apps::{Kind, Services, handle};

#[test]
fn themed_sources_and_live_glass_edits_match_cold_frames_without_repeated_filtering() {
    extern crate std;
    use gen_desktop::appearance::Theme;
    std::println!(
        "APPEARANCE_METADATA ui={} renderer={} gpu_scene={} source_key={}",
        core::mem::size_of::<UiState>(),
        core::mem::size_of::<Renderer<'static>>(),
        core::mem::size_of::<gpu_scene::SceneRenderer>(),
        core::mem::size_of::<BackdropKey>()
    );
    for mode in gen_system::graphics::Mode::ALL {
        let shell = gen_shell::Shell::new();
        let mut ui = UiState::new();
        ui.activate(Action::GraphicsMode(mode), 0);
        ui.activate(Action::AppearanceTheme(Theme::Ocean), 0);
        let mut memory = vec![0; CACHE_PIXELS];
        let mut cold_memory = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        let mut reference = vec![0; PIXELS];
        let mut cpu = Renderer::new(&mut memory).unwrap();
        let mut cold = Renderer::new(&mut cold_memory).unwrap();
        ui.open(Modal::Preferences, 1000);
        cpu.render(&mut pixels, &mut ui, &shell, 1400);
        let blurs = cpu.stats().backdrop_blurs;
        let builds = cpu.stats().wallpaper_builds;
        let y = layout::appearance::TRACK.y;
        ui.pointer(52, y, Phase::Down, &shell, 1410);
        for (i, x) in [128, 240, 360, 428].into_iter().enumerate() {
            let now = 1420 + i as u64 * 20;
            ui.pointer(x, y, Phase::Move, &shell, now);
            cpu.render(&mut pixels, &mut ui, &shell, now);
            cold.invalidate_scene_cache();
            cold.render(&mut reference, &mut ui, &shell, now);
            assert_eq!(
                pixels, reference,
                "cold source while the live preview changes: {mode:?}"
            );
            assert_eq!(cpu.stats().backdrop_blurs, blurs);
            assert_eq!(cpu.stats().wallpaper_builds, builds);
        }
        ui.pointer(428, y, Phase::Up, &shell, 1520);
        cpu.render(&mut pixels, &mut ui, &shell, 1520);
        cold.invalidate_scene_cache();
        cold.render(&mut reference, &mut ui, &shell, 1520);
        assert_eq!(pixels, reference);
        ui.activate(Action::AppearanceTheme(Theme::Dawn), 1600);
        cpu.render(&mut pixels, &mut ui, &shell, 1600);
        cold.invalidate_scene_cache();
        cold.render(&mut reference, &mut ui, &shell, 1600);
        assert_eq!(pixels, reference);
        assert_eq!(cpu.stats().wallpaper_builds, builds + 1);
        ui.revoke_private_content(1700);
        cpu.render(&mut pixels, &mut ui, &shell, 1700);
        ui.lock_prompt(1800);
        cpu.render(&mut pixels, &mut ui, &shell, 1900);
        assert!(cpu.task_pixels.iter().all(|p| *p == 0));
        assert!(cpu.modal.iter().all(|p| *p == 0));
    }
}

#[test]
fn controls_over_tag_search_keep_one_complete_source_match_cold_frames_and_clear_on_lock() {
    use gen_system::graphics::Mode;
    for mode in Mode::ALL {
        let shell = gen_shell::Shell::new();
        let mut ui = UiState::new();
        ui.activate(Action::GraphicsMode(mode), 0);
        let mut plan = ui.desktop().widgets().plan();
        plan.items[0].as_mut().unwrap().tags.add("temps").unwrap();
        ui.apply_widget_plan(plan).unwrap();
        ui.navigate(Screen::Widgets, 0);
        let (mut memory, mut cold_memory) = (vec![0; CACHE_PIXELS], vec![0; CACHE_PIXELS]);
        let (mut pixels, mut reference) = (vec![0; PIXELS], vec![0; PIXELS]);
        let mut cpu = Renderer::new(&mut memory).unwrap();
        let mut cold = Renderer::new(&mut cold_memory).unwrap();
        cpu.render(&mut pixels, &mut ui, &shell, 700);
        ui.open_search(800);
        for c in "temps".chars() {
            ui.activate(Action::Character(c), 850);
        }
        cpu.render(&mut pixels, &mut ui, &shell, 1100);
        assert_eq!(ui.local_search_count(), 1);
        let before = cpu.stats().backdrop_blurs;
        ui.open(Modal::Controls, 1200);
        cpu.render(&mut pixels, &mut ui, &shell, 1240);
        assert!(composition::private_controls(&ui));
        let source = cpu.task_pixels[..PIXELS].to_vec();
        for now in [1280, 1320, 1380, 1440] {
            cpu.render(&mut pixels, &mut ui, &shell, now);
            assert!(
                cpu.task_pixels[..PIXELS] == source,
                "source moved with Controls"
            );
            assert_eq!(
                cpu.stats().backdrop_blurs,
                before + u64::from(mode != Mode::Low)
            );
            cold.source = CachedSource::Empty;
            cold.last_frame = None;
            cold.render(&mut reference, &mut ui, &shell, now);
            assert!(pixels == reference, "{mode:?}, cold source at {now}");
        }
        let mut gpu = gpu_scene::SceneRenderer::default();
        let mut arena = vec![gen_graphics::Command::EMPTY; gen_graphics::MAX_COMMANDS];
        gpu.render(
            &mut gen_graphics::SceneFrame::new(&mut arena, 1440),
            &mut ui,
            &shell,
            1440,
            4,
        );
        ui.revoke_private_content(1480);
        cpu.render(&mut pixels, &mut ui, &shell, 1490);
        assert!(cpu.task_pixels[..PIXELS].iter().all(|p| *p == 0));
        assert!(cpu.modal.iter().all(|p| *p == 0));
        let mut frame = gen_graphics::SceneFrame::new(&mut arena, 1490);
        gpu.render(&mut frame, &mut ui, &shell, 1490, 4);
        for image in [gen_graphics::ImageId::SCENE, gen_graphics::ImageId::MODAL] {
            assert!(
                frame
                    .commands()
                    .unwrap()
                    .iter()
                    .any(|command| matches!(command,
                gen_graphics::Command::Begin { target, clear: 0 } if *target == image))
            );
            assert!(
                !frame
                    .commands()
                    .unwrap()
                    .iter()
                    .any(|command| matches!(command,
                gen_graphics::Command::Draw(d) if d.image == image))
            );
        }
        ui.lock_prompt(1500);
        cpu.render(&mut pixels, &mut ui, &shell, 1600);
        assert!(cpu.task_pixels.iter().all(|p| *p == 0));
        assert!(cpu.modal.iter().all(|p| *p == 0));
    }
}

#[test]
fn window_handoff_never_samples_private_content_after_the_cutoff_and_matches_cold_frames() {
    use gen_graphics::{Command, ImageId, Primitive, SceneFrame};
    for app in [
        gen_app_contract::AppId::Notes,
        gen_app_contract::AppId::Settings,
    ] {
        let (shell, mut ui) = setup();
        if app == gen_app_contract::AppId::Settings {
            ui.activate(Action::Launch(app), 200);
        }
        let (mut memory, mut cold_memory) = (vec![0; CACHE_PIXELS], vec![0; CACHE_PIXELS]);
        let (mut pixels, mut reference) = (vec![0; PIXELS], vec![0; PIXELS]);
        let mut cpu = Renderer::new(&mut memory).unwrap();
        let mut cold = Renderer::new(&mut cold_memory).unwrap();
        let mut gpu = gpu_scene::SceneRenderer::default();
        let mut arena = vec![Command::EMPTY; gen_graphics::MAX_COMMANDS];
        cpu.render(&mut pixels, &mut ui, &shell, 500);
        ui.activate(Action::Home, 600);
        let mut hidden_frames = 0;
        let mut fading_frames = 0;
        for now in (600..920).step_by(8) {
            ui.advance(now);
            let presentation = ui.window_presentation(now);
            cpu.render(&mut pixels, &mut ui, &shell, now);
            cold.source = CachedSource::Empty;
            cold.last_frame = None;
            cold.render(&mut reference, &mut ui, &shell, now);
            assert!(pixels == reference, "cold window handoff: {app:?} at {now}");
            let mut frame = SceneFrame::new(&mut arena, 1);
            gpu.render(&mut frame, &mut ui, &shell, now, 4);
            let mut output = false;
            let mut surface = None;
            let mut private_build = false;
            let mut icon_visible = false;
            let badge = crate::app_icons::transition_bounds(presentation.bounds);
            for command in frame.commands().unwrap() {
                match command {
                    Command::Begin { target, .. } => {
                        output = *target == ImageId::OUTPUT;
                        private_build |= *target == ImageId::SCENE;
                    }
                    Command::Draw(d)
                        if output
                            && d.image == ImageId::SCENE
                            && d.primitive == Primitive::Image
                            && d.source == layout::tasks::WINDOW =>
                    {
                        surface = Some(*d);
                    }
                    Command::Draw(d)
                        if output
                            && d.alpha == presentation.icon_alpha
                            && d.bounds.w > 0
                            && d.bounds.h > 0
                            && d.bounds.intersection(badge) == d.bounds =>
                    {
                        icon_visible = true;
                    }
                    _ => {}
                }
            }
            if presentation.content_alpha == 0 {
                hidden_frames += 1;
                assert!(surface.is_none(), "no private sample after the 80% handoff");
                assert!(
                    !private_build,
                    "an invisible window needs no private source rebuild"
                );
                // Deliberately corrupt the retained private surface. No output
                // pixel may depend on it once only the public icon remains.
                cpu.modal.fill(0x00ff00ff);
                cpu.render(&mut reference, &mut ui, &shell, now);
                assert_eq!(
                    pixels, reference,
                    "hidden private pixels leaked through the icon"
                );
            } else {
                let draw = surface.expect("visible native content");
                assert_eq!(draw.alpha, presentation.content_alpha);
                assert_eq!(draw.bounds, presentation.bounds);
                fading_frames += usize::from(draw.alpha < 255);
            }
            if presentation.icon_alpha > 0 {
                assert!(
                    icon_visible,
                    "public app icon missing after handoff: {app:?} at {now}"
                );
            }
        }
        assert!(hidden_frames > 0 && fading_frames > 0);
        ui.lock_prompt(1000);
        cpu.render(&mut pixels, &mut ui, &shell, 1100);
        assert!(cpu.modal.iter().all(|&p| p == 0));
        assert!(cpu.task_pixels.iter().all(|&p| p == 0));
    }
}

#[test]
fn controls_private_window_reuses_one_filtered_source_throughout_the_gesture() {
    use gen_app_contract::AppId;
    use gen_system::graphics::Mode;
    let shell = gen_shell::Shell::new();
    for mode in Mode::ALL {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.activate(Action::GraphicsMode(mode), 0);
        ui.activate(Action::Launch(AppId::Atlas), 10);
        ui.show_application(
            AppId::Atlas,
            handle(Kind::Atlas, AppEvent::Start, &mut Empty),
            10,
        );
        let (mut memory, mut pixels) = (vec![0; CACHE_PIXELS], vec![0; PIXELS]);
        let mut renderer = Renderer::new(&mut memory).unwrap();
        renderer.render(&mut pixels, &mut ui, &shell, 900);
        let before = renderer.stats().backdrop_blurs;
        ui.open(Modal::Controls, 1000);
        for now in [1000, 1020, 1060, 1120, 1200, 1400, 1600] {
            renderer.render(&mut pixels, &mut ui, &shell, now);
            assert!(matches!(renderer.source, CachedSource::Sheet(_)));
            assert_eq!(
                renderer.stats().backdrop_blurs,
                before + u64::from(mode != Mode::Low),
                "no per-frame Controls blur in {mode:?} at {now}"
            );
        }
        let source = renderer.task_pixels[..PIXELS].to_vec();
        assert_ne!(source, renderer.modal, "the endpoint must obscure app text");
        if mode == Mode::Low {
            assert_eq!(renderer.modal, renderer.frost);
        }
        // Once fully expanded, only the filtered transmission may occupy the
        // background. A poisoned sharp source cannot reveal unfiltered text.
        let point = Rect::new(0, HEIGHT as i32 - 2, WIDTH as i32, 2);
        let sample = |pixels: &[u32]| pixels[(point.y as usize + 1) * WIDTH + WIDTH / 4];
        let expected = sample(&pixels);
        renderer.task_pixels[..PIXELS].fill(0xffffff);
        renderer.render(&mut pixels, &mut ui, &shell, 1600);
        // The shared 256-step mix retains at most one rounding step of sharp.
        let actual = sample(&pixels);
        for shift in [0, 8, 16] {
            assert!(((actual >> shift) & 255).abs_diff((expected >> shift) & 255) <= 1);
        }
        renderer.task_pixels[..PIXELS].copy_from_slice(&source);
        ui.close(1700);
        renderer.render(&mut pixels, &mut ui, &shell, 2100);
        assert_eq!(ui.modal(), Some(Modal::Application(AppId::Atlas)));
        assert!(renderer.task_pixels[..PIXELS].iter().all(|&p| p == 0));
        assert!(renderer.modal.iter().all(|&p| p == 0));
    }
}

#[test]
fn controls_private_reversal_updates_profiles_and_lock_match_cold_composition() {
    use gen_app_contract::{AppId, communication::Tab};
    use gen_system::graphics::Mode;
    let shell = gen_shell::Shell::new();
    for parent in 0..3 {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        match parent {
            0 => {
                ui.activate(Action::Launch(AppId::Atlas), 0);
                ui.show_application(
                    AppId::Atlas,
                    handle(Kind::Atlas, AppEvent::Start, &mut Empty),
                    0,
                );
            }
            1 => ui.navigate(Screen::Settings, 0),
            _ => {
                ui.activate(Action::Communication(Tab::Contacts), 0);
            }
        }
        let (mut memory, mut reference_memory) = (vec![0; CACHE_PIXELS], vec![0; CACHE_PIXELS]);
        let (mut pixels, mut reference) = (vec![0; PIXELS], vec![0; PIXELS]);
        let mut retained = Renderer::new(&mut memory).unwrap();
        let mut cold = Renderer::new(&mut reference_memory).unwrap();
        for (step, now) in [
            500, 600, 640, 700, 900, 1000, 1040, 1080, 1300, 1600, 1900, 2200, 2500,
        ]
        .into_iter()
        .enumerate()
        {
            match step {
                1 => ui.open(Modal::Controls, now),
                4 => {
                    let mut status = ui.status();
                    status.utc_seconds = Some(1_793_700_060);
                    ui.set_status(status);
                }
                5 => ui.close(now),
                7 => ui.open(Modal::Controls, now),
                9 => {
                    ui.activate(Action::GraphicsMode(Mode::Balanced), now);
                }
                10 => {
                    ui.activate(Action::GraphicsMode(Mode::Low), now);
                }
                11 => {
                    ui.activate(Action::GraphicsMode(Mode::Maximum), now);
                }
                12 => ui.lock_prompt(now),
                _ => {}
            }
            retained.render(&mut pixels, &mut ui, &shell, now);
            cold.source = CachedSource::Empty;
            cold.last_frame = None;
            cold.render(&mut reference, &mut ui, &shell, now);
            assert!(pixels == reference, "Controls parent={parent} step={step}");
        }
        assert!(retained.modal.iter().all(|&p| p == 0));
        assert!(retained.task_pixels.iter().all(|&p| p == 0));
    }
}

#[test]
fn settings_data_sharing_transmission_never_reintroduces_the_retained_sharp_page() {
    let shell = gen_shell::Shell::new();
    let mut ui = UiState::new();
    ui.navigate(Screen::Settings, 0);
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut memory).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 500);
    let before = renderer.stats().backdrop_blurs;
    ui.open(Modal::DataSharing, 600);
    renderer.render(&mut pixels, &mut ui, &shell, 1000);
    assert!(matches!(renderer.source, CachedSource::Sheet(_)));
    assert_eq!(renderer.stats().backdrop_blurs, before + 1);
    assert_ne!(&renderer.task_pixels[..PIXELS], renderer.modal);
    renderer.task_pixels[..PIXELS].fill(0);
    renderer.render(&mut pixels, &mut ui, &shell, 1000);
    let black_sharp = pixels.clone();
    renderer.task_pixels[..PIXELS].fill(0xffffff);
    renderer.render(&mut pixels, &mut ui, &shell, 1000);
    let interior = layout::PANEL.inset(24);
    for y in interior.y..interior.y + interior.h {
        for x in interior.x..interior.x + interior.w {
            let at = y as usize * WIDTH + x as usize;
            assert_eq!(pixels[at], black_sharp[at], "unfiltered text at ({x},{y})");
        }
    }
    assert_ne!(
        pixels, black_sharp,
        "the sharp scene still reflects in the rim"
    );
    let white_sharp = pixels.clone();
    renderer.modal.fill(0xffffff);
    renderer.render(&mut pixels, &mut ui, &shell, 1000);
    assert!(
        (interior.y..interior.y + interior.h).any(|y| (interior.x..interior.x + interior.w).any(
            |x| {
                let at = y as usize * WIDTH + x as usize;
                pixels[at] != white_sharp[at]
            }
        )),
        "the sheet remains transparent to its filtered source"
    );
    assert_eq!(renderer.stats().backdrop_blurs, before + 1);
}

#[test]
fn settings_sheet_reversal_source_updates_profiles_and_lock_match_cold_composition() {
    let shell = gen_shell::Shell::new();
    let mut ui = UiState::new();
    ui.navigate(Screen::Settings, 0);
    let (mut memory, mut reference_memory) = (vec![0; CACHE_PIXELS], vec![0; CACHE_PIXELS]);
    let (mut pixels, mut reference) = (vec![0; PIXELS], vec![0; PIXELS]);
    let mut renderer = Renderer::new(&mut memory).unwrap();
    let mut fresh = Renderer::new(&mut reference_memory).unwrap();
    for (step, now) in [
        500, 600, 650, 900, 1000, 1100, 1140, 1180, 1240, 1500, 1800, 2100, 2400,
    ]
    .into_iter()
    .enumerate()
    {
        match step {
            1 => ui.open(Modal::DataSharing, now),
            4 => {
                let mut status = ui.status();
                status.utc_seconds = Some(1_793_700_060);
                ui.set_status(status);
            }
            5 => ui.close(now),
            7 => ui.open(Modal::DataSharing, now),
            9 => {
                ui.activate(Action::GraphicsMode(gen_system::graphics::Mode::Low), now);
            }
            10 => {
                ui.activate(
                    Action::GraphicsMode(gen_system::graphics::Mode::Maximum),
                    now,
                );
            }
            11 => {
                ui.activate(Action::Refraction(0), now);
            }
            12 => ui.lock_prompt(now),
            _ => {}
        }
        renderer.render(&mut pixels, &mut ui, &shell, now);
        fresh.source = CachedSource::Empty;
        fresh.render(&mut reference, &mut ui, &shell, now);
        assert_eq!(pixels, reference, "Settings→DataSharing step={step}");
    }
    assert!(renderer.modal.iter().all(|&p| p == 0));
    assert!(renderer.task_pixels.iter().all(|&p| p == 0));
}

#[test]
fn backdrop_class_invalidates_source_and_prepared_commands_independently_of_revision() {
    let shell = gen_shell::Shell::new();
    let mut ui = UiState::new();
    let mut arena = vec![gen_graphics::Command::EMPTY; gen_graphics::MAX_COMMANDS];
    let scene = gpu_scene::SceneRenderer::default();
    let prepared = scene
        .prepare(
            &mut gen_graphics::SceneFrame::new(&mut arena, 1),
            &mut ui,
            &shell,
            500,
            4,
        )
        .unwrap();
    let key = BackdropKey::new(&ui, &shell, 500);
    // Deliberately bypass the usual invalidation to prove the semantic stamp is
    // complete rather than relying only on all future callers bumping revision.
    ui.modal = Some(Modal::DataSharing);
    assert!(key != BackdropKey::new(&ui, &shell, 500));
    assert!(!prepared.current(&ui, &shell, 1, 4));
}

#[test]
fn low_sheet_normalization_also_protects_a_mismatched_legacy_backdrop_argument() {
    use gen_graphics::{Command, ImageId, Primitive, SceneFrame, glass::Glass};
    let mut ui = UiState::new();
    ui.activate(Action::GraphicsMode(gen_system::graphics::Mode::Low), 0);
    ui.open(Modal::DataSharing, 0);
    let pair = composition::sheet_backdrop(
        &ui,
        MaterialBackdrop::new(
            Backdrop::Texture(ImageId::SCENE),
            Backdrop::Texture(ImageId::MODAL),
        ),
    );
    assert_eq!(pair.class(), BackdropClass::ComposedContent);
    assert!(matches!(pair.sharp, Backdrop::Texture(ImageId::MODAL)));
    assert!(matches!(pair.filtered, Backdrop::Texture(ImageId::MODAL)));
    let mut commands = [Command::EMPTY; 4];
    let mut frame = SceneFrame::new(&mut commands, 1);
    Canvas::recording(&mut frame, WIDTH, HEIGHT)
        .unwrap()
        .with_graphics_mode(gen_system::graphics::Mode::Low)
        .with_material_backdrop(pair)
        .optical_glass(
            layout::PANEL,
            Backdrop::Texture(ImageId::SCENE),
            layout::PANEL,
            24,
            Glass::new(85, 0, 56).with_roughness(96),
        );
    assert!(
        frame
            .commands()
            .unwrap()
            .iter()
            .any(|c| matches!(c, Command::Draw(d)
        if d.primitive == Primitive::Image && d.image == ImageId::MODAL))
    );
    assert!(
        !frame
            .commands()
            .unwrap()
            .iter()
            .any(|c| matches!(c, Command::Draw(d)
        if d.image == ImageId::SCENE))
    );
}

#[test]
fn launcher_vertical_reversal_source_updates_and_controls_match_cold_composition() {
    use gen_app_contract::{
        Text,
        communication::{Contact, Projection, Tab},
    };
    let mut shell = gen_shell::Shell::new();
    shell
        .execute("unlock", 0, &mut alloc::string::String::new())
        .unwrap();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    let mut memory = vec![0; CACHE_PIXELS];
    let mut reference_memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut reference = vec![0; PIXELS];
    let mut retained = Renderer::new(&mut memory).unwrap();
    for i in 0..24 {
        let now = 1000 + i * 120;
        match i {
            1 => {
                ui.pointer(120, HEIGHT as i32 - 64, Phase::Down, &shell, now);
            }
            2..=6 => {
                ui.pointer(
                    120,
                    HEIGHT as i32 - 64 - (i as i32 - 1) * 80,
                    Phase::Move,
                    &shell,
                    now,
                );
            }
            7 => {
                ui.pointer(120, 200, Phase::Up, &shell, now);
            }
            10 => {
                let Some(Effect::Communication(r)) =
                    ui.activate(Action::Communication(Tab::Contacts), now)
                else {
                    panic!("request")
                };
                let mut p = Projection::EMPTY;
                p.available = true;
                p.contacts[0] = Some(Contact {
                    id: 1,
                    name: Text::literal("Updated contact"),
                    number: Text::literal("012345"),
                    favorite: true,
                });
                assert!(ui.complete_communication(r.generation, p));
            }
            12 => {
                ui.open(Modal::Controls, now);
            }
            16 => {
                ui.close(now);
            }
            20 => {
                ui.clear_private_view(now);
            }
            _ => {}
        }
        retained.render(&mut pixels, &mut ui, &shell, now);
        ui.mark_dirty();
        Renderer::new(&mut reference_memory)
            .unwrap()
            .render(&mut reference, &mut ui, &shell, now);
        assert!(
            pixels == reference,
            "retained/fresh mismatch at launcher step {i}"
        );
    }
}
struct Empty;
impl Services for Empty {
    fn read(&mut self, _: &mut [u8]) -> Result<usize, AppError> {
        Err(AppError::NotFound)
    }
    fn write(&mut self, _: &[u8]) -> Result<(), AppError> {
        Ok(())
    }
    fn resource(&mut self, _: Resource) -> Result<(), AppError> {
        Err(AppError::Unsupported)
    }
}
fn setup() -> (gen_shell::Shell, UiState) {
    let shell = gen_shell::Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    for (i, kind) in [Kind::Camera, Kind::Atlas, Kind::Notes]
        .into_iter()
        .enumerate()
    {
        let now = 10 + i as u64 * 10;
        let Some(Effect::Task(TaskIntent::Open { request, .. })) =
            ui.activate(Action::Launch(kind.id()), now)
        else {
            panic!("open")
        };
        assert!(ui.complete_application(
            kind.id(),
            request,
            handle(kind, AppEvent::Resume, &mut Empty),
            now
        ));
    }
    ui.activate(Action::ReducedMotion, 100);
    (shell, ui)
}

#[test]
fn application_regions_match_full_recomposition_with_overlaps_input_and_security() {
    use gen_app_contract::{
        AppId, Text,
        scene::{AppScene, Node, NodeKind},
    };
    for mode in gen_system::graphics::Mode::ALL {
        let shell = gen_shell::Shell::new();
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.activate(Action::GraphicsMode(mode), 0);
        ui.activate(Action::Launch(AppId::Notes), 1);
        let mut scene = AppScene::default();
        for i in 0..3 {
            scene.nodes[i] = Some(Node {
                id: i as u16 + 1,
                kind: NodeKind::Text,
                x: 24,
                y: 200 + i as u16 * 12,
                width: 400,
                height: 60,
                text: Text::literal("Texte superposé — 東京"),
                value: 2,
            });
        }
        scene.nodes[3] = Some(Node {
            id: 4,
            kind: NodeKind::TextArea,
            x: 24,
            y: 350,
            width: 160,
            height: 200,
            text: Text::literal("Une phrase qui traverse plusieurs lignes, sans perte de pixels."),
            value: 0,
        });
        ui.show_application(AppId::Notes, scene, 1);
        let mut memory = vec![0; CACHE_PIXELS];
        let mut reference_memory = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        let mut reference = vec![0; PIXELS];
        let mut cpu = Renderer::new(&mut memory).unwrap();
        let mut full = Renderer::new(&mut reference_memory).unwrap();
        cpu.render(&mut pixels, &mut ui, &shell, 2000);
        let revision = ui.composition_revision();
        let builds = ui.application_stats().text_builds;
        ui.show_application(AppId::Notes, scene, 2001);
        assert_eq!(ui.composition_revision(), revision);
        assert_eq!(ui.application_stats().text_builds, builds);
        let mut regional = 0;
        for i in 0..28 {
            let now = 2100 + i * 100;
            match i {
                0..=5 => {
                    scene.nodes[1].as_mut().unwrap().text = if i % 2 == 0 {
                        Text::literal("Court")
                    } else {
                        Text::literal("Un nouveau texte plus long à effacer correctement")
                    };
                    ui.show_application(AppId::Notes, scene, now);
                }
                6 => {
                    ui.activate(Action::FocusApplication(4), now);
                }
                10..=16 => {
                    ui.key(gen_hal::KeyCode::Character('é'), now);
                }
                17 => {
                    ui.key(gen_hal::KeyCode::Left, now);
                }
                20 => {
                    ui.notify("Notification", now);
                }
                23 => {
                    ui.open_power_menu(now);
                }
                25 => {
                    ui.revoke_private_content(now);
                }
                _ => {}
            }
            let damage = cpu.render_frame(&mut pixels, &mut ui, &shell, now).unwrap();
            regional += usize::from(matches!(damage, FrameDamage::Region(_)));
            // Independent full paint, same logical state and exact timestamp.
            ui.mark_dirty();
            full.last_frame = None;
            full.render(&mut reference, &mut ui, &shell, now);
            assert!(pixels == reference, "{mode:?}: pixels differ at step {i}");
        }
        assert!(regional >= 5, "local updates must actually use regions");
        assert!(
            ui.app_text.get(4).is_none(),
            "revocation releases private metrics"
        );
    }
}
#[test]
fn application_regions_preserve_consent_and_revocation_overlays() {
    use gen_app_contract::{
        AppId, Permissions, Text,
        actions::{Descriptor, Invocation, ReviewView},
        scene::{AppScene, Node, NodeKind},
    };
    for mode in gen_system::graphics::Mode::ALL {
        for consent in [false, true] {
            let shell = gen_shell::Shell::new();
            let mut ui = UiState::new();
            ui.sync_applications(&shell);
            ui.activate(Action::GraphicsMode(mode), 0);
            ui.activate(Action::Launch(AppId::Notes), 1);
            let mut scene = AppScene::default();
            scene.nodes[0] = Some(Node {
                id: 1,
                kind: NodeKind::Text,
                x: 24,
                y: 200,
                width: 400,
                height: 60,
                text: Text::literal("Before"),
                value: 2,
            });
            ui.show_application(AppId::Notes, scene, 1);
            if consent {
                ui.action_review(
                    Some(ReviewView {
                        id: 42,
                        caller: AppId::Notes,
                        caller_name: Text::literal("Notes"),
                        descriptor: Descriptor {
                            target: AppId::Camera,
                            application: Text::literal("Camera"),
                            action: 1,
                            key: Text::literal("photo"),
                            title: Text::literal("Photographier"),
                            parameters: [None; 3],
                            permissions: Permissions::NONE,
                            account_required: false,
                            assistant_allowed: false,
                            result: None,
                        },
                        invocation: Invocation::new(1, [None; 3]).unwrap(),
                        remembered: false,
                    }),
                    500,
                );
            } else {
                ui.activate(Action::Integrations(AppId::Notes), 500);
            }
            let mut memory = vec![0; CACHE_PIXELS];
            let mut reference_memory = vec![0; CACHE_PIXELS];
            let mut pixels = vec![0; PIXELS];
            let mut reference = vec![0; PIXELS];
            let mut retained = Renderer::new(&mut memory).unwrap();
            retained.render(&mut pixels, &mut ui, &shell, 2000);
            for (i, text) in ["Updated underneath", "Short"].into_iter().enumerate() {
                let now = 2100 + i as u64 * 100;
                scene.nodes[0].as_mut().unwrap().text = Text::literal(text);
                ui.show_application(AppId::Notes, scene, now);
                assert!(
                    matches!(
                        retained.render_frame(&mut pixels, &mut ui, &shell, now),
                        Some(FrameDamage::Region(_))
                    ),
                    "overlay must preserve regional rendering"
                );
                ui.mark_dirty();
                Renderer::new(&mut reference_memory).unwrap().render(
                    &mut reference,
                    &mut ui,
                    &shell,
                    now,
                );
                assert!(
                    pixels == reference,
                    "{mode:?}, consent={consent}: application update erased the overlay"
                );
            }
        }
    }
}

#[test]
fn vector_regions_preserve_notifications_and_consent() {
    use alloc::sync::Arc;
    use gen_app_contract::{
        AppId,
        scene::AppScene,
        vector::{Asset, AssetId},
    };
    for mode in gen_system::graphics::Mode::ALL {
        for overlay in [false, true] {
            let shell = gen_shell::Shell::new();
            let mut ui = UiState::new();
            ui.sync_applications(&shell);
            ui.activate(Action::GraphicsMode(mode), 0);
            let Some(Effect::Task(TaskIntent::Open { request, .. })) =
                ui.activate(Action::Launch(AppId::Camera), 0)
            else {
                panic!("open")
            };
            let document = gen_vector::compiler::compile(r#"<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" fill="red"><animate attributeName="opacity" values=".25;1;.25" dur="2s" repeatCount="indefinite"/></circle></svg>"#).unwrap();
            let resource =
                gen_vector::resource::Resource::load(&gen_vector::encode(&document).unwrap())
                    .unwrap();
            let asset = AssetId::new(1).unwrap();
            let mut scene = AppScene::default();
            {
                let mut view = gen_uix::View::new(&mut scene, "Animated app");
                // One vector under the authorization panel and one across the toast.
                view.vector(
                    1,
                    asset,
                    gen_uix::Bounds::new(24, 200, 96, 96),
                    "Panel activity",
                );
                view.vector(
                    2,
                    asset,
                    gen_uix::Bounds::new(24, 544, 96, 96).bottom(),
                    "Toast activity",
                );
                view.finish().unwrap();
            }
            assert!(ui.complete_application_vectors(
                AppId::Camera,
                request,
                scene,
                Some(Arc::from([Asset {
                    id: asset,
                    resource
                }])),
                0
            ));
            if overlay {
                ui.activate(Action::Integrations(AppId::Camera), 500);
            }
            ui.notify("Notification", 900);
            let mut memory = vec![0; CACHE_PIXELS];
            let mut reference_memory = vec![0; CACHE_PIXELS];
            let mut pixels = vec![0; PIXELS];
            let mut reference = vec![0; PIXELS];
            let mut retained = Renderer::new(&mut memory).unwrap();
            for time in 1000..1040 {
                ui.prepare_vectors(time);
                ui.publish_vectors(time);
            }
            retained.render(&mut pixels, &mut ui, &shell, 1040);
            for time in 1041..1080 {
                ui.prepare_vectors(time);
                ui.publish_vectors(time);
            }
            assert!(matches!(
                retained.render_frame(&mut pixels, &mut ui, &shell, 1080),
                Some(FrameDamage::Region(_))
            ));
            ui.mark_dirty();
            Renderer::new(&mut reference_memory).unwrap().render(
                &mut reference,
                &mut ui,
                &shell,
                1080,
            );
            assert!(
                pixels == reference,
                "{mode:?}, panel={overlay}: SVG update erased system chrome"
            );
            ui.revoke_private_content(1090);
            assert!(ui.vector_pixels().is_none());
            assert!(ui.vector_staging().is_none());
        }
    }
}

#[test]
fn live_task_icons_match_cold_frames_through_rail_changes_close_profile_changes_and_lock() {
    let (shell, mut ui) = setup();
    ui.activate(Action::Home, 200);
    let (mut memory, mut reference_memory) = (vec![0; CACHE_PIXELS], vec![0; CACHE_PIXELS]);
    let (mut pixels, mut reference) = (vec![0; PIXELS], vec![0; PIXELS]);
    let mut renderer = Renderer::new(&mut memory).unwrap();
    for frame in 0..64 {
        let now = 800 + frame * 16;
        match frame {
            2 => {
                ui.pointer(450, 300, Phase::Down, &shell, now);
            }
            3..=22 => {
                ui.pointer(450 - (frame - 2) as i32 * 20, 300, Phase::Move, &shell, now);
            }
            23 => {
                ui.pointer(50, 300, Phase::Up, &shell, now);
            }
            35 => ui.set_status(gen_hal::status::DeviceStatus {
                utc_seconds: Some(1794136200),
                ..Default::default()
            }),
            42 => {
                ui.activate(
                    Action::GraphicsMode(gen_system::graphics::Mode::Balanced),
                    now,
                );
            }
            55 => {
                ui.activate(Action::CloseTask(gen_app_contract::AppId::Atlas), now);
            }
            60 => ui.notify("Test", now),
            _ => {}
        }
        renderer
            .render_frame(&mut pixels, &mut ui, &shell, now)
            .unwrap();
        ui.mark_dirty();
        Renderer::new(&mut reference_memory).unwrap().render_frame(
            &mut reference,
            &mut ui,
            &shell,
            now,
        );
        assert_eq!(pixels, reference, "retained/cold mismatch at frame {frame}");
    }
    assert_eq!(ui.open_task_count(), 2);
    assert!(
        renderer.task_pixels.iter().all(|&pixel| pixel == 0),
        "live task icons never build private bitmap previews"
    );
    ui.system_button(gen_hal::SystemButton::Power, 2000);
    assert_eq!(
        renderer.render_frame(&mut pixels, &mut ui, &shell, 2000),
        Some(FrameDamage::Full)
    );
    assert!(pixels.iter().all(|&p| p == 0));
    assert!(renderer.task_pixels.iter().all(|&p| p == 0));
    assert!(renderer.source == CachedSource::Empty);
    assert!(renderer.modal.iter().all(|&p| p == 0));
    assert!(renderer.scratch.iter().all(|&p| p == 0));
    assert_eq!(ui.open_task_count(), 0);
}

#[test]
fn composition_source_ownership_survives_modal_window_launcher_and_profile_changes() {
    let (shell, mut ui) = setup();
    let (mut memory, mut reference_memory) = (vec![0; CACHE_PIXELS], vec![0; CACHE_PIXELS]);
    let (mut pixels, mut reference) = (vec![0; PIXELS], vec![0; PIXELS]);
    let mut retained = Renderer::new(&mut memory).unwrap();
    let mut rebuilt = Renderer::new(&mut reference_memory).unwrap();
    for step in 0..8 {
        let at = 1000 + step * 600;
        match step {
            0 => {
                ui.activate(Action::Home, at);
            }
            1 | 7 => {
                ui.activate(Action::ResumeTask(gen_app_contract::AppId::Camera), at);
            }
            3 => ui.navigate(Screen::Home, at),
            2 | 5 => ui.open(Modal::Preferences, at),
            4 => ui.navigate(Screen::Privacy, at),
            6 => {
                ui.activate(Action::GraphicsMode(gen_system::graphics::Mode::Low), at);
                ui.navigate(Screen::Home, at);
            }
            _ => unreachable!(),
        }
        for delta in [0, 48, 160, 290, 450] {
            let now = at + delta;
            retained.render(&mut pixels, &mut ui, &shell, now);
            rebuilt.source = CachedSource::Empty;
            rebuilt.render(&mut reference, &mut ui, &shell, now);
            assert_eq!(pixels, reference, "step={step} delta={delta}");
        }
    }
}
#[test]
fn every_window_shadow_tracks_an_actual_surface_and_fades_before_the_icon_endpoint() {
    use gen_graphics::{Command, ImageId, Primitive, SceneFrame};
    let (shell, mut ui) = setup();
    let mut scene: gpu_scene::SceneRenderer = Default::default();
    let mut commands = vec![Command::EMPTY; 8192];
    let mut frame = SceneFrame::new(&mut commands, 1);
    scene.render(&mut frame, &mut ui, &shell, 500, 4);
    ui.activate(Action::Home, 600);
    let mut frame = SceneFrame::new(&mut commands, 2);
    scene.render(&mut frame, &mut ui, &shell, 660, 4);
    let mut output = false;
    let mut shadows = alloc::vec::Vec::new();
    let mut surfaces = alloc::vec::Vec::new();
    for command in frame.commands().unwrap() {
        match command {
            Command::Begin { target, .. } => output = *target == ImageId::OUTPUT,
            Command::Draw(d)
                if output && d.primitive == Primitive::Shadow && d.parameters[1] == 8 =>
            {
                shadows.push(d.bounds.inset(d.parameters[1]))
            }
            Command::Draw(d)
                if output
                    && d.primitive == Primitive::Image
                    && d.source == layout::tasks::WINDOW =>
            {
                surfaces.push(d.bounds)
            }
            _ => {}
        }
    }
    assert!(!shadows.is_empty());
    for rect in shadows {
        assert!(
            surfaces.contains(&rect),
            "shadow without its matching window: {rect:?}"
        );
    }
    assert_eq!(composition::window_shadow_alpha(Rect::new(0, 0, 64, 64)), 0);
    assert_eq!(
        composition::window_shadow_alpha(Rect::new(0, 0, 304, 506)),
        48
    );
}

#[test]
fn launcher_rail_cache_rebuilds_preserve_the_gesture_trace_and_every_pixel() {
    #[inline(never)]
    fn fixture(
        mode: gen_system::graphics::Mode,
    ) -> (
        alloc::boxed::Box<gen_shell::Shell>,
        alloc::boxed::Box<UiState>,
    ) {
        let mut shell = alloc::boxed::Box::new(gen_shell::Shell::new());
        shell
            .execute("unlock", 0, &mut alloc::string::String::new())
            .unwrap();
        let mut ui = alloc::boxed::Box::new(UiState::new());
        ui.sync_applications(&shell);
        let mut status = ui.status();
        status.utc_seconds = Some(1_793_700_000);
        status.battery_percent = Some(78);
        ui.set_status(status);
        ui.activate(Action::ReducedMotion, 0);
        for (index, kind) in [Kind::Camera, Kind::Atlas, Kind::Notes]
            .into_iter()
            .enumerate()
        {
            let now = 10 + index as u64 * 10;
            let Some(Effect::Task(TaskIntent::Open { request, .. })) =
                ui.activate(Action::Launch(kind.id()), now)
            else {
                panic!("native task open")
            };
            assert!(ui.complete_application(
                kind.id(),
                request,
                handle(kind, AppEvent::Resume, &mut Empty),
                now
            ));
            ui.close(now + 1);
        }
        ui.activate(Action::ReducedMotion, 100);
        ui.activate(Action::GraphicsMode(mode), 100);
        ui.navigate(Screen::Home, 200);
        (shell, ui)
    }
    let mut divergences = alloc::vec::Vec::new();
    for mode in gen_system::graphics::Mode::ALL {
        let (shell, mut ui) = fixture(mode);
        let (reference_shell, mut reference_ui) = fixture(mode);
        let (mut memory, mut reference_memory) = (vec![0; CACHE_PIXELS], vec![0; CACHE_PIXELS]);
        let (mut pixels, mut reference_pixels) = (vec![0; PIXELS], vec![0; PIXELS]);
        let mut retained = Renderer::new(&mut memory).unwrap();
        let mut reference = Renderer::new(&mut reference_memory).unwrap();
        retained.render(&mut pixels, &mut ui, &shell, 800);
        reference.render(
            &mut reference_pixels,
            &mut reference_ui,
            &reference_shell,
            800,
        );
        assert_eq!(pixels, reference_pixels);
        for frame in 0..240 {
            let now = 1000 + frame * 16;
            let phase = frame % 80;
            let (from, to) = if frame / 80 % 2 == 0 {
                (450, 30)
            } else {
                (30, 450)
            };
            let event = match phase {
                0 => Some((from, Phase::Down)),
                1..=20 => Some((from + (to - from) * phase as i32 / 20, Phase::Move)),
                21 => Some((to, Phase::Up)),
                _ => None,
            };
            if let Some((x, phase)) = event {
                ui.pointer(x, HEIGHT as i32 / 2 + 48, phase, &shell, now);
                reference_ui.pointer(x, HEIGHT as i32 / 2 + 48, phase, &reference_shell, now);
            }
            reference.invalidate_scene_cache();
            let trace = |state: &UiState| {
                (
                    state.screen(),
                    state.modal(),
                    state.page_offset(now),
                    state.page_position(now),
                    state.horizontal_dragging(),
                    state.interacting(),
                    state.open_task_scroll_offset(),
                    state.app_scroll_offset(),
                    state.widget_scroll_offset(),
                )
            };
            assert_eq!(
                trace(&ui),
                trace(&reference_ui),
                "cache invalidation changed input at {mode:?} frame {frame}"
            );
            assert_eq!(
                ui.composition_revision(),
                reference_ui.composition_revision()
            );
            retained.render(&mut pixels, &mut ui, &shell, now);
            reference.render(
                &mut reference_pixels,
                &mut reference_ui,
                &reference_shell,
                now,
            );
            assert_eq!(
                trace(&ui),
                trace(&reference_ui),
                "rendering changed the trace at {mode:?} frame {frame}"
            );
            if let Some(pixel) = pixels
                .iter()
                .zip(&reference_pixels)
                .position(|(a, b)| a != b)
            {
                divergences.push((
                    mode,
                    frame,
                    pixel % WIDTH,
                    pixel / WIDTH,
                    pixels[pixel],
                    reference_pixels[pixel],
                    ui.page_position(now),
                    reference_ui.page_position(now),
                    ui.horizontal_dragging(),
                    reference_ui.horizontal_dragging(),
                ));
                break;
            }
        }
    }
    assert!(
        divergences.is_empty(),
        "first retained/reference divergence in each profile: {divergences:?}"
    );
}

#[test]
fn scene_cache_invalidation_rebuilds_the_source_and_preserves_its_private_erasure() {
    let (shell, mut ui) = setup();
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut memory).unwrap();
    ui.activate(Action::Home, 200);
    renderer.render(&mut pixels, &mut ui, &shell, 260);
    assert!(matches!(renderer.source, CachedSource::Window(_)));
    assert!(renderer.modal.iter().any(|&pixel| pixel != 0));
    let expected = pixels.clone();
    renderer.modal.fill(0xdeadbeef);
    renderer.invalidate_scene_cache();
    assert!(
        matches!(renderer.source, CachedSource::Window(_)),
        "invalid reuse must not lose the private surface owner"
    );
    renderer.render(&mut pixels, &mut ui, &shell, 260);
    assert_eq!(
        pixels, expected,
        "an invalid scene source must be rebuilt even with the same key"
    );
    renderer.invalidate_scene_cache();
    renderer.render(&mut pixels, &mut ui, &shell, 600);
    assert!(renderer.source == CachedSource::Empty);
    assert!(
        renderer.modal.iter().all(|&pixel| pixel == 0),
        "finishing the window still erases its private source"
    );
}

mod pc_polish;
