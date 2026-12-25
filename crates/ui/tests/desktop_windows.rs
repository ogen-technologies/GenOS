use gen_app_contract::{
    AppError, AppId,
    scene::{AppEvent, AppScene, Node, NodeKind},
    tasks::TaskIntent,
};
use gen_builtin_apps::{Kind, Services};
use gen_desktop::windows::Mode;
use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_ui::{Action, Effect, Modal, Phase, Renderer, Screen, UiState};
#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;

struct Local;
impl Services for Local {
    fn read(&mut self, _: &mut [u8]) -> Result<usize, AppError> {
        Err(AppError::NotFound)
    }
    fn write(&mut self, _: &[u8]) -> Result<(), AppError> {
        Ok(())
    }
    fn resource(&mut self, _: gen_app_contract::Resource) -> Result<(), AppError> {
        Err(AppError::Unsupported)
    }
}
fn fixture() -> (Shell, Box<UiState>) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.set_window_mode(Mode::Windowed, 0);
    (shell, ui)
}
fn eight_fixture() -> (Shell, Box<UiState>, gen_app_contract::vector::Assets) {
    use gen_app_contract::{
        AppManifest, ExecutableArchitecture, ExecutableTarget, FIELD_CAPACITY, Permissions,
        SURFACE_WINDOWED, Text, ViewportConstraints,
    };
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    for n in 100..108 {
        shell
            .trusted_applications_mut()
            .activate_verified(
                AppId([n; 32]),
                [7; 32],
                AppManifest {
                    target: Some(ExecutableTarget {
                        architecture: ExecutableArchitecture::Aarch64,
                        surfaces: SURFACE_WINDOWED,
                        viewport: ViewportConstraints {
                            min_width: 320,
                            min_height: 160,
                            max_width: 1600,
                            max_height: 1200,
                        },
                        required_inputs: 0,
                    }),
                    bundle: Text::new(&format!("org.test.desktop{n}")).unwrap(),
                    name: Text::literal("Window"),
                    description: Text::EMPTY,
                    version: 1,
                    abi: 5,
                    data_schema: 1,
                    icon_color: 0x88ccbb,
                    permissions: Permissions::NONE,
                    fields: [None; FIELD_CAPACITY],
                    integration: None,
                },
                [n; 32],
                0,
            )
            .unwrap();
    }
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.set_window_mode(Mode::Windowed, 0);
    let document = gen_vector::compiler::compile(
        r#"<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" fill="red"/></svg>"#,
    )
    .unwrap();
    let resource =
        gen_vector::resource::Resource::load(&gen_vector::encode(&document).unwrap()).unwrap();
    let assets: gen_app_contract::vector::Assets =
        std::sync::Arc::from(vec![gen_app_contract::vector::Asset {
            id: gen_app_contract::vector::AssetId::new(1).unwrap(),
            resource,
        }]);
    for n in 100..108 {
        let Some(Effect::Task(TaskIntent::Open { app, request })) =
            ui.activate(Action::Launch(AppId([n; 32])), u64::from(n) * 20)
        else {
            panic!("eight admitted slots");
        };
        let mut scene = AppScene::default();
        scene.nodes[0] = Some(Node {
            id: 1,
            kind: NodeKind::Label,
            x: 24,
            y: 24,
            width: 200,
            height: 44,
            text: Text::literal("Retained text"),
            value: 0,
        });
        scene.nodes[1] = Some(Node {
            id: 2,
            kind: NodeKind::Vector,
            x: 40,
            y: 90,
            width: 64,
            height: 64,
            text: Text::literal("Circle"),
            value: 1,
        });
        assert!(ui.complete_application_vectors(
            app,
            request,
            scene,
            Some(assets.clone()),
            u64::from(n) * 20 + 1
        ));
    }
    for now in 8000..8040 {
        ui.prepare_vectors(now);
        for slot in 0..8 {
            ui.publish_presentation_vector(
                gen_graphics::ImageId(gen_graphics::ImageId::PRESENTATION_BASE + slot),
                now,
            );
        }
    }
    (shell, ui, assets)
}

#[test]
fn eight_window_painters_and_preflight_reuse_all_retained_resources_without_allocations() {
    let (shell, mut ui, _assets) = eight_fixture();
    assert_eq!(ui.desktop_window_count(), 8);
    assert_eq!(ui.presentation_vector_pixels().count(), 8);
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut memory = vec![0; gen_ui::CACHE_PIXELS];
    let mut cpu = Renderer::new(&mut memory).unwrap();
    cpu.render(&mut pixels, &mut ui, &shell, 9000);
    let mut graphics = gen_ui::gpu_scene::SceneRenderer::default();
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let mut warm = SceneFrame::new(&mut commands, 1);
    graphics.render(&mut warm, &mut ui, &shell, 9000, 4);
    warm.commands().unwrap();
    let window = ui.desktop_window(AppId([107; 32])).unwrap();
    let (x, y) = (window.bounds.x + 22, window.bounds.y + 20);
    ui.pointer(x, y, Phase::Down, &shell, 10000);
    let (_, counts) = allocations::measure(|| {
        for i in 1..=12 {
            let now = 10000 + i * 16;
            ui.pointer(x + i as i32, y + i as i32, Phase::Move, &shell, now);
            assert!(ui.desktop_gpu_fits(&shell, now));
            cpu.render(&mut pixels, &mut ui, &shell, now);
            let mut frame = SceneFrame::new(&mut commands, 1);
            graphics.render(&mut frame, &mut ui, &shell, now, 4);
            frame.commands().unwrap();
        }
    });
    assert_eq!(counts.allocations, 0);
    assert_eq!(counts.reallocations, 0);
    assert!(ui.retained_presentation_bytes() < 8 * 1024 * 1024);
    ui.revoke_private_content(11000);
    assert_eq!(ui.desktop_window_count(), 0);
    assert_eq!(ui.presentation_vector_pixels().count(), 0);
}

#[test]
fn an_overloaded_valid_desktop_selects_software_without_discarding_its_scenes() {
    let (shell, mut ui, _assets) = eight_fixture();
    let text = gen_app_contract::Text::new(&"i".repeat(96)).unwrap();
    for n in 100..108 {
        let Some(Effect::Task(TaskIntent::Open { app, request })) =
            ui.activate(Action::ResumeTask(AppId([n; 32])), 10000 + u64::from(n))
        else {
            panic!("resume");
        };
        let mut scene = AppScene::default();
        for (i, slot) in scene.nodes.iter_mut().enumerate() {
            *slot = Some(Node {
                id: i as u16 + 1,
                kind: NodeKind::TextArea,
                x: 24,
                y: 24,
                width: 240,
                height: 200,
                text,
                value: 0,
            });
        }
        assert!(ui.complete_application(app, request, scene, 12000 + u64::from(n)));
    }
    let count = ui.desktop_gpu_command_count(&shell, 20000).unwrap();
    assert!(count > MAX_COMMANDS, "count={count}");
    assert!(!ui.desktop_gpu_fits(&shell, 20000));
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut memory = vec![0; gen_ui::CACHE_PIXELS];
    assert!(
        Renderer::new(&mut memory)
            .unwrap()
            .render(&mut pixels, &mut ui, &shell, 20000)
    );
    assert_eq!(ui.desktop_window_count(), 8);
    assert!(pixels.iter().any(|p| *p != 0));
}

#[test]
fn desktop_keyboard_focus_activates_only_its_window_and_does_not_force_the_soft_keyboard() {
    let (shell, mut ui) = fixture();
    let request = open(&mut ui, Kind::Notes, 100);
    let mut scene = AppScene::default();
    scene.nodes[0] = Some(Node {
        id: 1,
        kind: NodeKind::TextInput,
        x: 24,
        y: 24,
        width: 200,
        height: 44,
        text: gen_app_contract::Text::EMPTY,
        value: 0,
    });
    scene.nodes[1] = Some(Node {
        id: 2,
        kind: NodeKind::Button,
        x: 24,
        y: 100,
        width: 44,
        height: 44,
        text: gen_app_contract::Text::EMPTY,
        value: 0,
    });
    assert!(ui.complete_application(AppId::Notes, request, scene, 800));
    gpu(&mut ui, &shell, 900);
    assert_eq!(ui.key(gen_hal::KeyCode::Tab, 1000), None);
    assert_eq!(ui.desktop_keyboard_target().unwrap().0, 1);
    assert!(!ui.keyboard().visible());
    ui.key(gen_hal::KeyCode::Tab, 1020);
    assert_eq!(ui.desktop_keyboard_target().unwrap().0, 2);
    assert_eq!(
        ui.key(gen_hal::KeyCode::Enter, 1040),
        Some(Effect::AppEvent(AppId::Notes, AppEvent::Activate(2)))
    );
    ui.key(
        gen_hal::KeyCode::Physical {
            code: 15,
            modifiers: 1,
        },
        1060,
    );
    assert_eq!(ui.desktop_keyboard_target().unwrap().0, 1);
    ui.revoke_private_content(1100);
    assert!(ui.desktop_keyboard_target().is_none());
}

#[test]
fn bounded_damage_recomposes_old_and_new_window_regions_exactly() {
    let (shell, mut ui) = fixture();
    open(&mut ui, Kind::Notes, 100);
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut memory = vec![0; gen_ui::CACHE_PIXELS];
    let mut renderer = Renderer::new(&mut memory).unwrap();
    renderer
        .render_frame(&mut pixels, &mut ui, &shell, 800)
        .unwrap();
    let w = ui.desktop_window(AppId::Notes).unwrap();
    let (x, y) = (w.bounds.x + 22, w.bounds.y + 20);
    ui.pointer(x, y, Phase::Down, &shell, 900);
    renderer.render(&mut pixels, &mut ui, &shell, 900);
    ui.pointer(x + 18, y + 18, Phase::Move, &shell, 930);
    let damage = renderer
        .render_frame(&mut pixels, &mut ui, &shell, 930)
        .unwrap();
    assert!(matches!(damage, gen_ui::FrameDamage::Regions(_)));
    let mut reference = vec![0; gen_ui::PIXELS];
    let mut other = vec![0; gen_ui::CACHE_PIXELS];
    let mut fresh = Renderer::new(&mut other).unwrap();
    ui.invalidate();
    fresh
        .render_frame(&mut reference, &mut ui, &shell, 930)
        .unwrap();
    assert_eq!(pixels, reference);
    let mut damage = gen_ui::DamageSet::empty();
    for i in 0..17 {
        damage.add(gen_ui::Rect::new(i * 3, 100, 2, 2));
    }
    assert!(damage.is_full());
}
fn open(ui: &mut UiState, kind: Kind, now: u64) -> u64 {
    let Some(Effect::Task(TaskIntent::Open { app, request })) =
        ui.activate(Action::Launch(kind.id()), now)
    else {
        panic!("ordinary task open");
    };
    assert_eq!(app, kind.id());
    assert!(ui.complete_application(
        app,
        request,
        gen_builtin_apps::handle(kind, AppEvent::Start, &mut Local),
        now + 1
    ));
    request
}
fn gpu(ui: &mut UiState, shell: &Shell, now: u64) -> Vec<Command> {
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut arena, 1);
    gen_ui::gpu_scene::SceneRenderer::default().render(&mut frame, ui, shell, now, 4);
    let commands = frame.commands().unwrap().to_vec();
    gen_ui::gpu_scene::SceneRenderer::submitted(ui, now);
    commands
}
fn tap(ui: &mut UiState, shell: &Shell, r: gen_ui::Rect, now: u64) -> Option<Effect> {
    let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
    ui.pointer(x, y, Phase::Down, shell, now);
    ui.pointer(x, y, Phase::Up, shell, now + 20)
}

#[test]
fn windowed_open_returns_home_renders_multiple_scenes_and_minimizes_into_existing_task_bar() {
    let (shell, mut ui) = fixture();
    ui.navigate(Screen::Applications, 100);
    open(&mut ui, Kind::Notes, 500);
    assert_eq!(ui.screen(), Screen::Home);
    let first = ui.desktop_window(AppId::Notes).unwrap();
    assert!(first.bounds.width < gen_ui::WIDTH as i32);
    gpu(&mut ui, &shell, 1100);
    open(&mut ui, Kind::Camera, 1200);
    let commands = gpu(&mut ui, &shell, 1800);
    assert_eq!(ui.desktop_window_count(), 2);
    assert!(commands.len() < MAX_COMMANDS);
    let camera = ui.desktop_window(AppId::Camera).unwrap();
    let minimize = ui.desktop_window_controls(camera)[0];
    assert_eq!(tap(&mut ui, &shell, minimize, 1900), None);
    if gen_ui::layout::desktop::ENABLED {
        assert!(!ui.desktop_window_interactive(AppId::Camera, 1920));
        gpu(&mut ui, &shell, 2120);
    }
    assert!(ui.desktop_window(AppId::Camera).unwrap().minimized);
    assert_eq!(ui.modal(), None);
    assert_eq!(ui.open_task_count(), 2);
    if gen_ui::layout::desktop::ENABLED {
        assert!(
            ui.desktop_dock()
                .any(|(a, _)| a == Action::ResumeTask(AppId::Camera))
        );
    } else {
        assert!(ui.open_task_bounds(AppId::Camera, 2200).is_some());
    }
    assert!(matches!(
        ui.activate(Action::ResumeTask(AppId::Camera), 2300),
        Some(Effect::Task(TaskIntent::Open {
            app: AppId::Camera,
            ..
        }))
    ));
    assert!(!ui.desktop_window(AppId::Camera).unwrap().minimized);
    assert_eq!(
        ui.desktop_window(AppId::Notes).unwrap().bounds,
        first.bounds
    );
}

#[test]
fn chrome_moves_resizes_cancels_and_closes_only_its_task_without_piercing_a_system_cover() {
    let (shell, mut ui) = fixture();
    open(&mut ui, Kind::Notes, 100);
    gpu(&mut ui, &shell, 800);
    let original = ui.desktop_window(AppId::Notes).unwrap();
    let (x, y) = (original.bounds.x + 22, original.bounds.y + 20);
    ui.pointer(x, y, Phase::Down, &shell, 900);
    ui.pointer(x + 20, y + 36, Phase::Move, &shell, 930);
    assert_ne!(
        ui.desktop_window(AppId::Notes).unwrap().bounds,
        original.bounds
    );
    ui.pointer(x + 20, y + 36, Phase::Cancel, &shell, 950);
    assert_eq!(
        ui.desktop_window(AppId::Notes).unwrap().bounds,
        original.bounds
    );
    let (x, y) = (
        original.bounds.x + original.bounds.width - 10,
        original.bounds.y + original.bounds.height - 10,
    );
    ui.pointer(x, y, Phase::Down, &shell, 1000);
    ui.pointer(x - 80, y - 90, Phase::Move, &shell, 1040);
    ui.pointer(x - 80, y - 90, Phase::Up, &shell, 1060);
    let resized = ui.desktop_window(AppId::Notes).unwrap();
    assert!(
        resized.bounds.width < original.bounds.width
            && resized.bounds.height < original.bounds.height
    );
    let close = ui.desktop_window_controls(resized)[2];
    ui.open(Modal::Controls, 1200);
    gpu(&mut ui, &shell, 1800);
    tap(&mut ui, &shell, close, 1900);
    assert_eq!(
        ui.desktop_window_count(),
        1,
        "system cover cannot pass a tap through"
    );
    // On a wide desktop this point can belong to a widget in the covering
    // overview. Its legitimate child surface must close before the overview.
    if ui.modal() != Some(Modal::Controls) {
        ui.close(2000);
        gpu(&mut ui, &shell, 2300);
    }
    assert_eq!(ui.modal(), Some(Modal::Controls));
    ui.close(2400);
    gpu(&mut ui, &shell, 2800);
    let effect = tap(&mut ui, &shell, close, 2900);
    let effect = if gen_ui::layout::desktop::ENABLED {
        assert_eq!(
            effect, None,
            "the last scene remains owned through its fade"
        );
        assert!(!ui.desktop_window_interactive(AppId::Notes, 2920));
        gpu(&mut ui, &shell, 3120);
        ui.take_deferred_effect()
    } else {
        effect
    };
    assert_eq!(effect, Some(Effect::Task(TaskIntent::Close(AppId::Notes))));
    assert!(ui.take_deferred_effect().is_none());
    assert_eq!(ui.desktop_window_count(), 0);
}

#[test]
fn native_nodes_share_responsive_touch_geometry_cpu_gpu_and_private_retirement() {
    let (shell, mut ui) = fixture();
    let request = open(&mut ui, Kind::Notes, 100);
    let mut scene = AppScene::default();
    scene.nodes[0] = Some(Node {
        id: 55,
        kind: NodeKind::Button,
        x: 200,
        y: 100,
        width: 80,
        height: 80,
        text: gen_app_contract::Text::literal("Secret"),
        value: 0,
    });
    assert!(ui.complete_application(AppId::Notes, request, scene, 101));
    gpu(&mut ui, &shell, 800);
    let target = ui.application_target(55, 900).unwrap();
    assert_eq!(
        tap(&mut ui, &shell, target, 900),
        Some(Effect::AppEvent(AppId::Notes, AppEvent::Activate(55)))
    );
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 1000);
    assert!(pixels.iter().any(|p| *p != 0));
    let commands = gpu(&mut ui, &shell, 1000);
    assert!(!commands.is_empty());
    ui.clear_private_view(1100);
    assert_eq!(ui.desktop_window_count(), 0);
    assert!(ui.application_target(55, 1200).is_none());
    assert_eq!(
        ui.window_mode(),
        Mode::Windowed,
        "public host capability survives private erasure"
    );
    assert!(
        !ui.complete_application(AppId::Notes, request, scene, 1300),
        "late old scene cannot recreate a closed window"
    );
}

#[test]
fn desktop_motion_and_both_painters_allocate_nothing_and_do_not_add_a_blur() {
    let (shell, mut ui) = fixture();
    open(&mut ui, Kind::Notes, 100);
    gpu(&mut ui, &shell, 800);
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut cpu = Renderer::new(&mut cache).unwrap();
    cpu.render(&mut pixels, &mut ui, &shell, 900);
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut graphics = gen_ui::gpu_scene::SceneRenderer::default();
    let mut frame = SceneFrame::new(&mut arena, 1);
    graphics.render(&mut frame, &mut ui, &shell, 900, 4);
    frame.commands().unwrap();
    let blurs = (cpu.stats().backdrop_blurs, graphics.blurs);
    let window = ui.desktop_window(AppId::Notes).unwrap();
    let (x, y) = (window.bounds.x + 24, window.bounds.y + 20);
    let (_, cost) = allocations::measure(|| {
        ui.pointer(x, y, Phase::Down, &shell, 1000);
        for i in 1..=12 {
            let now = 1000 + i * 16;
            ui.pointer(x + i as i32, y + i as i32, Phase::Move, &shell, now);
            cpu.render(&mut pixels, &mut ui, &shell, now);
            let mut frame = SceneFrame::new(&mut arena, 1);
            graphics.render(&mut frame, &mut ui, &shell, now, 4);
            frame.commands().unwrap();
        }
        ui.pointer(x + 12, y + 12, Phase::Up, &shell, 1220);
    });
    assert_eq!(cost.allocations, 0, "{cost:?}");
    assert_eq!(cost.reallocations, 0, "{cost:?}");
    assert_eq!(blurs, (cpu.stats().backdrop_blurs, graphics.blurs));
    // Eight public descriptors, including generation/atlas slot, remain tiny.
    assert!(std::mem::size_of::<gen_desktop::windows::Workspace>() < 1024);
}

#[test]
fn pc_controls_global_backdrop_reuses_public_sources_without_allocations_or_filtering() {
    if !gen_ui::layout::desktop::ENABLED {
        return;
    }
    for mode in gen_system::graphics::Mode::ALL {
        let (shell, mut ui) = fixture();
        ui.activate(Action::GraphicsMode(mode), 0);
        open(&mut ui, Kind::Notes, 100);
        let mut pixels = vec![0; gen_ui::PIXELS];
        let mut cache = vec![0; gen_ui::CACHE_PIXELS];
        let mut cpu = Renderer::new(&mut cache).unwrap();
        let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
        let mut graphics = gen_ui::gpu_scene::SceneRenderer::default();
        cpu.render(&mut pixels, &mut ui, &shell, 800);
        let mut frame = SceneFrame::new(&mut arena, 1);
        graphics.render(&mut frame, &mut ui, &shell, 800, 4);
        frame.commands().unwrap();
        let blurs = (cpu.stats().backdrop_blurs, graphics.blurs);
        let (_, cost) = allocations::measure(|| {
            ui.open(Modal::Controls, 1000);
            for now in [1000, 1040, 1080, 1300] {
                cpu.render(&mut pixels, &mut ui, &shell, now);
                let predicted = ui.desktop_gpu_command_count(&shell, now).unwrap();
                let mut frame = SceneFrame::new(&mut arena, 1);
                graphics.render(&mut frame, &mut ui, &shell, now, 4);
                let commands = frame.commands().unwrap();
                assert!(commands.len() <= predicted && predicted <= MAX_COMMANDS);
                assert!(
                    commands.iter().any(|command| matches!(
                        command,
                    Command::Draw(draw) if draw.primitive == gen_graphics::Primitive::Backdrop
                        && draw.image == gen_graphics::ImageId::WALLPAPER
                        && draw.bounds == gen_ui::layout::CANVAS
                    )),
                    "the GPU must compose the global public backdrop too"
                );
            }
            ui.close(1400);
            cpu.render(&mut pixels, &mut ui, &shell, 1440);
            ui.open(Modal::Controls, 1440);
            cpu.render(&mut pixels, &mut ui, &shell, 1800);
            let mut frame = SceneFrame::new(&mut arena, 1);
            graphics.render(&mut frame, &mut ui, &shell, 1800, 4);
            frame.commands().unwrap();
            ui.open_search(1900);
            for now in [1900, 1916, 1948, 1980, 2300] {
                cpu.render(&mut pixels, &mut ui, &shell, now);
                let mut frame = SceneFrame::new(&mut arena, 1);
                graphics.render(&mut frame, &mut ui, &shell, now, 4);
                frame.commands().unwrap();
            }
            ui.activate(Action::CloseSearch, 2400);
            cpu.render(&mut pixels, &mut ui, &shell, 2440);
            ui.open_search(2440);
            cpu.render(&mut pixels, &mut ui, &shell, 2800);
            let mut frame = SceneFrame::new(&mut arena, 1);
            graphics.render(&mut frame, &mut ui, &shell, 2800, 4);
            frame.commands().unwrap();
        });
        assert_eq!(cost.allocations, 0, "{mode:?}: {cost:?}");
        assert_eq!(cost.reallocations, 0, "{mode:?}: {cost:?}");
        assert_eq!(blurs, (cpu.stats().backdrop_blurs, graphics.blurs));
    }
}
