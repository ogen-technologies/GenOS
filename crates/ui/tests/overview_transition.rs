//! The former overview route is now the live Home orbit / side rail. Preserve
//! continuity, source reuse and revocation coverage on that actual route.
use gen_app_contract::{AppId, scene::AppScene};
use gen_graphics::{Command, ImageId, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_ui::{Action, CACHE_PIXELS, PIXELS, Phase, Renderer, Screen, UiState};

fn frame(
    renderer: &mut gen_ui::gpu_scene::SceneRenderer,
    ui: &mut UiState,
    shell: &Shell,
    now: u64,
) -> Vec<Command> {
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut commands, 1);
    renderer.render(&mut frame, ui, shell, now, 4);
    frame.commands().unwrap().to_vec()
}
fn setup() -> (Shell, UiState, gen_ui::gpu_scene::SceneRenderer) {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    let mut renderer = Default::default();
    for (i, id) in [AppId::Camera, AppId::Atlas, AppId::Notes]
        .into_iter()
        .enumerate()
    {
        let now = 1000 + i as u64 * 1000;
        ui.activate(Action::Launch(id), now);
        ui.show_application(id, AppScene::default(), now);
        frame(&mut renderer, &mut ui, &shell, now + 400);
    }
    ui.navigate(Screen::Home, 4000);
    frame(&mut renderer, &mut ui, &shell, 4500);
    assert_eq!(ui.open_task_count(), 3);
    (shell, ui, renderer)
}

#[test]
fn live_identities_morph_into_either_rail_without_bitmap_rebuilds_or_blurs() {
    for direction in [-1, 1] {
        let (shell, mut ui, mut renderer) = setup();
        let initial: Vec<_> = ui.open_task_placements(5000).collect();
        let start = if direction < 0 { 400 } else { 80 };
        ui.pointer(start, 650, Phase::Down, &shell, 5000);
        for (step, distance) in [0, 1, 16, 48, 96, 160, 240].into_iter().enumerate() {
            let now = 5010 + step as u64 * 20;
            ui.pointer(start + direction * distance, 650, Phase::Move, &shell, now);
            let commands = frame(&mut renderer, &mut ui, &shell, now);
            let placements: Vec<_> = ui.open_task_placements(now).collect();
            assert_eq!(
                placements.iter().map(|p| p.app).collect::<Vec<_>>(),
                initial.iter().map(|p| p.app).collect::<Vec<_>>()
            );
            if distance == 0 {
                assert_eq!(placements, initial);
            }
            assert!(!commands.iter().any(|c| matches!(
                c,
                Command::Blur { .. }
                    | Command::Begin {
                        target: ImageId::SCENE | ImageId(9..=14),
                        ..
                    }
            )));
            let viewport = ui.open_task_layout(now).viewport;
            for placement in placements {
                let shell = placement.icon.inset(1);
                assert!(
                    commands.iter().any(
                        |c| matches!(c,Command::Draw(d) if d.bounds==shell && d.clip==viewport)
                    ),
                    "missing shared live icon {placement:?}"
                );
            }
        }
    }
}

#[test]
fn horizontal_release_and_cancellation_start_from_the_displayed_task_geometry() {
    for cancel in [false, true] {
        let (shell, mut ui, mut renderer) = setup();
        ui.pointer(400, 650, Phase::Down, &shell, 5000);
        ui.pointer(240, 650, Phase::Move, &shell, 5060);
        frame(&mut renderer, &mut ui, &shell, 5100);
        let held: Vec<_> = ui.open_task_placements(5100).collect();
        ui.pointer(
            240,
            650,
            if cancel { Phase::Cancel } else { Phase::Up },
            &shell,
            5100,
        );
        frame(&mut renderer, &mut ui, &shell, 5100);
        assert_eq!(ui.open_task_placements(5100).collect::<Vec<_>>(), held);
        frame(&mut renderer, &mut ui, &shell, 5600);
        assert_eq!(ui.open_task_count(), 3);
        assert_eq!(
            ui.screen(),
            if cancel {
                Screen::Home
            } else {
                Screen::Applications
            }
        );
    }
}

#[test]
fn software_progress_zero_is_exact_and_reversing_the_drag_reuses_filtered_pixels() {
    let (shell, mut ui, _) = setup();
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 5000);
    let before = pixels.clone();
    let blurs = renderer.stats().backdrop_blurs;
    ui.pointer(400, 650, Phase::Down, &shell, 5000);
    renderer.render(&mut pixels, &mut ui, &shell, 5000);
    assert_pixels(&pixels, &before);
    for (now, x) in [(5030, 300), (5060, 200), (5090, 300), (5120, 400)] {
        ui.pointer(x, 650, Phase::Move, &shell, now);
        renderer.render(&mut pixels, &mut ui, &shell, now);
    }
    ui.pointer(400, 650, Phase::Cancel, &shell, 5120);
    renderer.render(&mut pixels, &mut ui, &shell, 5600);
    assert_eq!(renderer.stats().backdrop_blurs, blurs);
    assert_eq!(ui.screen(), Screen::Home);
    assert_pixels(&pixels, &before);
}

#[test]
fn revocation_clears_live_identities_and_all_reserved_private_gpu_owners() {
    let (shell, mut ui, mut renderer) = setup();
    ui.open(gen_ui::Modal::Controls, 5000);
    frame(&mut renderer, &mut ui, &shell, 5060);
    ui.clear_private_view(5070);
    ui.open(gen_ui::Modal::Unlock, 5070);
    let commands = frame(&mut renderer, &mut ui, &shell, 5080);
    assert_eq!(ui.open_task_count(), 0);
    assert!(ui.open_task_placements(5080).next().is_none());
    for id in [3, 6, 7, 9, 10, 11, 12, 13, 14] {
        assert!(
            commands.contains(&Command::Begin {
                target: ImageId(id),
                clear: 0
            }),
            "private owner {id}"
        );
    }
}

#[test]
fn graphics_profiles_and_reduced_motion_keep_the_same_direct_finger_geometry() {
    let mut reference = None;
    for mode in gen_system::graphics::Mode::ALL {
        let (shell, mut ui, mut renderer) = setup();
        ui.activate(Action::GraphicsMode(mode), 4600);
        ui.activate(Action::ReducedMotion, 4700);
        ui.pointer(400, 650, Phase::Down, &shell, 5000);
        ui.pointer(280, 650, Phase::Move, &shell, 5050);
        frame(&mut renderer, &mut ui, &shell, 5050);
        let placements: Vec<_> = ui.open_task_placements(5050).collect();
        if let Some(expected) = &reference {
            assert_eq!(&placements, expected);
        } else {
            reference = Some(placements);
        }
    }
}

fn assert_pixels(actual: &[u32], expected: &[u32]) {
    let changed: Vec<_> = actual
        .iter()
        .zip(expected)
        .enumerate()
        .filter(|(i, (a, b))| {
            a != b
                && !gen_ui::layout::tasks::INDICATOR
                    .contains((i % gen_ui::WIDTH) as i32, (i / gen_ui::WIDTH) as i32)
        })
        .map(|(i, (a, b))| (i % gen_ui::WIDTH, i / gen_ui::WIDTH, *a, *b))
        .collect();
    assert!(
        changed.is_empty(),
        "{} pixels changed, first {:?}",
        changed.len(),
        &changed[..changed.len().min(12)]
    );
}
