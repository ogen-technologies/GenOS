use gen_app_contract::AppId;
use gen_graphics::{Command, Draw, ImageId, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_ui::{Action, Modal, Phase, Screen, UiState, gpu_scene::SceneRenderer};

fn frame(renderer: &mut SceneRenderer, ui: &mut UiState, shell: &Shell, now: u64) -> Vec<Command> {
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut scene = SceneFrame::new(&mut arena, 1);
    renderer.render(&mut scene, ui, shell, now, 4);
    let commands = scene
        .commands()
        .expect("bounded window composition")
        .to_vec();
    SceneRenderer::submitted(ui, now);
    commands
}
fn setup(page: Screen, app: AppId) -> (Shell, UiState, SceneRenderer) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    let mut renderer = SceneRenderer::default();
    ui.navigate(page, 0);
    ui.activate(Action::Launch(AppId::Notes), 100);
    frame(&mut renderer, &mut ui, &shell, 500);
    ui.close(600);
    frame(&mut renderer, &mut ui, &shell, 1000);
    ui.activate(Action::Launch(app), 1100);
    frame(&mut renderer, &mut ui, &shell, 1500);
    (shell, ui, renderer)
}
fn window(commands: &[Command]) -> Draw {
    let mut output = false;
    commands
        .iter()
        .find_map(|command| match command {
            Command::Begin { target, .. } => {
                output = *target == ImageId::OUTPUT;
                None
            }
            Command::Draw(draw) if output && draw.image == ImageId::SCENE => Some(*draw),
            _ => None,
        })
        .expect("foreground morph")
}
fn no_task_previews(commands: &[Command]) {
    assert!(!commands.iter().any(|command| matches!(command, Command::Draw(draw) if (9..15).contains(&draw.image.0) && draw.alpha > 0)),
        "live task icons must never sample an old private preview");
}
#[test]
fn fast_slow_and_paused_lifts_return_the_original_page_without_rendering_task_previews() {
    for page in [Screen::Home, Screen::Applications, Screen::Widgets] {
        for app in [AppId::Camera, AppId::Settings] {
            for (interval, initial_hold, end_hold) in [
                (4, 0, 0),
                (16, 900, 0),
                (80, 0, 0),
                (120, 0, 300),
                (16, 0, 900),
            ] {
                let (shell, mut ui, mut renderer) = setup(page, app);
                let y = gen_ui::HEIGHT as i32 - 3;
                ui.pointer(240, y, Phase::Down, &shell, 1600);
                for step in 1..=8 {
                    let now = 1600 + initial_hold + step * interval;
                    ui.pointer(240, y - step as i32 * 24, Phase::Move, &shell, now);
                    let commands = frame(&mut renderer, &mut ui, &shell, now);
                    no_task_previews(&commands);
                    assert!(window(&commands).bounds.w < gen_ui::WIDTH as i32);
                }
                let end = 1600 + initial_hold + 8 * interval + end_hold;
                let before = window(&frame(&mut renderer, &mut ui, &shell, end));
                ui.pointer(240, y - 192, Phase::Up, &shell, end);
                let released = frame(&mut renderer, &mut ui, &shell, end);
                assert_eq!(
                    window(&released).bounds,
                    before.bounds,
                    "release keeps the finger's exact rectangle"
                );
                no_task_previews(&released);
                for tick in [16, 160, 320] {
                    no_task_previews(&frame(&mut renderer, &mut ui, &shell, end + tick));
                }
                assert_eq!(ui.screen(), page, "{interval} ms reports, hold {end_hold}");
                assert_eq!(ui.modal(), None);
                assert_eq!(ui.open_task_count(), 2);
            }
        }
    }
}
#[test]
fn a_stationary_lift_never_changes_route_or_window_geometry_before_release() {
    let (shell, mut ui, mut renderer) = setup(Screen::Applications, AppId::Camera);
    let y = gen_ui::HEIGHT as i32 - 3;
    ui.pointer(240, y, Phase::Down, &shell, 1600);
    ui.pointer(240, y - 170, Phase::Move, &shell, 1660);
    let before = window(&frame(&mut renderer, &mut ui, &shell, 1660));
    assert!(
        !ui.needs_frame(1700),
        "a stationary lift has no obsolete hold-to-switcher deadline"
    );
    for now in [1756, 1800, 1900, 2400] {
        let commands = frame(&mut renderer, &mut ui, &shell, now);
        assert_eq!(window(&commands).bounds, before.bounds);
        no_task_previews(&commands);
        assert_eq!(ui.modal(), Some(Modal::Application(AppId::Camera)));
        assert!(
            ui.application_visible(),
            "an uncommitted lift keeps foreground policy"
        );
    }
    ui.pointer(240, y - 170, Phase::Up, &shell, 2410);
    frame(&mut renderer, &mut ui, &shell, 2730);
    assert_eq!(ui.screen(), Screen::Applications);
    assert_eq!(ui.modal(), None);
}
#[test]
fn delayed_batched_and_final_coalesced_reports_choose_the_same_return() {
    for (delay, coalesced) in [(0, false), (400, false), (400, true)] {
        let (shell, mut ui, mut renderer) = setup(Screen::Widgets, AppId::Camera);
        let y = gen_ui::HEIGHT as i32 - 3;
        ui.pointer_sample(240, y, Phase::Down, &shell, 1600, 1600 + delay);
        for lift in (20..=80).step_by(20) {
            ui.pointer_sample(240, y - lift, Phase::Move, &shell, 1620, 1620 + delay);
        }
        if !coalesced {
            ui.pointer_sample(240, y - 200, Phase::Move, &shell, 1660, 1660 + delay);
        }
        ui.pointer_sample(240, y - 200, Phase::Up, &shell, 1670, 1670 + delay);
        no_task_previews(&frame(&mut renderer, &mut ui, &shell, 1690 + delay));
        frame(&mut renderer, &mut ui, &shell, 2000 + delay);
        assert_eq!(ui.screen(), Screen::Widgets);
        assert_eq!(ui.modal(), None);
    }
}
#[test]
fn cancellation_reversal_and_insufficient_lift_restore_the_foreground_window() {
    for (cancel, reverse) in [(true, false), (false, true), (false, false)] {
        let (shell, mut ui, mut renderer) = setup(Screen::Applications, AppId::Settings);
        let y = gen_ui::HEIGHT as i32 - 3;
        ui.pointer(240, y, Phase::Down, &shell, 1600);
        let lift = if cancel || reverse { 170 } else { 44 };
        ui.pointer(240, y - lift, Phase::Move, &shell, 1660);
        no_task_previews(&frame(&mut renderer, &mut ui, &shell, 2000));
        let end = if reverse { y } else { y - lift };
        ui.pointer(
            240,
            end,
            if cancel { Phase::Cancel } else { Phase::Up },
            &shell,
            2100,
        );
        frame(&mut renderer, &mut ui, &shell, 2500);
        assert_eq!(ui.screen(), Screen::Settings);
        assert_eq!(ui.open_task_count(), 2);
    }
}
#[test]
fn reduced_motion_and_interrupting_a_resume_preserve_the_current_return_view() {
    for reduced in [false, true] {
        let (shell, mut ui, mut renderer) = setup(Screen::Widgets, AppId::Camera);
        if reduced {
            ui.activate(Action::ReducedMotion, 1550);
        }
        ui.activate(Action::CenterHome, 1600);
        frame(&mut renderer, &mut ui, &shell, 2000);
        ui.activate(Action::ResumeTask(AppId::Camera), 2100);
        let y = gen_ui::HEIGHT as i32 - 3;
        ui.pointer(240, y, Phase::Down, &shell, 2140);
        ui.pointer(240, y - 170, Phase::Up, &shell, 2500);
        frame(&mut renderer, &mut ui, &shell, 2820);
        assert_eq!(ui.screen(), Screen::Home);
        assert_eq!(ui.modal(), None);
        assert_eq!(ui.open_task_count(), 2);
    }
}
