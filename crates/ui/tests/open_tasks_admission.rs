use gen_app_contract::{AppId, tasks::TaskIntent};
use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_system::graphics::Mode;
use gen_ui::{Action, Effect, Screen, UiState, gpu_scene::SceneRenderer};

fn frame(ui: &mut UiState, shell: &Shell, now: u64) {
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut arena, now);
    SceneRenderer::default().render(&mut frame, ui, shell, now, 4);
    assert!(frame.commands().is_ok());
    SceneRenderer::submitted(ui, now);
}
fn open(ui: &mut UiState, id: AppId, now: u64) {
    assert!(
        matches!(ui.activate(Action::Launch(id), now), Some(Effect::Task(TaskIntent::Open { app, .. })) if app == id)
    );
}
#[test]
fn only_new_apps_from_the_library_wait_500ms_and_lifecycle_stays_immediate() {
    for mode in Mode::ALL {
        for screen in [Screen::Home, Screen::Widgets, Screen::Applications] {
            let shell = Shell::new();
            let mut ui = UiState::new();
            ui.sync_applications(&shell);
            ui.activate(Action::GraphicsMode(mode), 0);
            ui.navigate(screen, 0);
            frame(&mut ui, &shell, 700);
            open(&mut ui, AppId::Camera, 1000);
            assert_eq!(ui.open_task_count(), 1);
            assert_eq!(ui.open_task_app(0), Some(AppId::Camera));
            frame(&mut ui, &shell, 1499);
            assert_eq!(
                ui.open_task_bounds(AppId::Camera, 1499).is_none(),
                screen == Screen::Applications
            );
            if screen == Screen::Applications {
                assert_eq!(ui.presentation_deadline(), Some(1500));
                assert!(ui.needs_frame(1500));
            }
            frame(&mut ui, &shell, 1500);
            assert!(ui.open_task_bounds(AppId::Camera, 1500).is_some());
            assert_eq!(ui.presentation_deadline(), None);
        }
    }
}
#[test]
fn independent_launches_keep_their_deadlines_and_lock_discards_admissions() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.navigate(Screen::Applications, 0);
    frame(&mut ui, &shell, 700);
    open(&mut ui, AppId::Camera, 1000);
    open(&mut ui, AppId::Notes, 1200);
    assert_eq!(ui.open_task_count(), 2);
    assert_eq!(ui.presentation_deadline(), Some(1500));
    frame(&mut ui, &shell, 1500);
    assert!(ui.open_task_bounds(AppId::Camera, 1500).is_some());
    assert!(ui.open_task_bounds(AppId::Notes, 1500).is_none());
    assert_eq!(ui.presentation_deadline(), Some(1700));
    ui.clear_private_view(1501);
    frame(&mut ui, &shell, 1800);
    assert_eq!(ui.open_task_count(), 0);
    assert_eq!(ui.presentation_deadline(), None);
    assert_eq!(ui.open_task_placements(1800).count(), 0);
}
#[test]
fn an_already_visible_app_is_not_hidden_again_on_resume() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.navigate(Screen::Applications, 0);
    frame(&mut ui, &shell, 700);
    open(&mut ui, AppId::Camera, 1000);
    frame(&mut ui, &shell, 1500);
    open(&mut ui, AppId::Camera, 1600);
    frame(&mut ui, &shell, 1600);
    assert!(ui.open_task_bounds(AppId::Camera, 1600).is_some());
    assert_eq!(ui.open_task_count(), 1);
    assert_eq!(ui.presentation_deadline(), None);
}
