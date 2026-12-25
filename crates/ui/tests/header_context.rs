use gen_app_contract::AppId;
use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_ui::{Action, Screen, UiState, gpu_scene::SceneRenderer};

fn frame(ui: &mut UiState, shell: &Shell, now: u64) {
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut f = SceneFrame::new(&mut arena, now);
    SceneRenderer::default().render(&mut f, ui, shell, now, 4);
    assert!(f.commands().is_ok());
    SceneRenderer::submitted(ui, now);
}
#[test]
fn side_launchers_supply_the_date_and_windows_exchange_it_smoothly_with_time() {
    for screen in [Screen::Home, Screen::Applications, Screen::Widgets] {
        for app in [AppId::Camera, AppId::Settings] {
            let shell = Shell::new();
            let mut ui = UiState::new();
            ui.sync_applications(&shell);
            ui.navigate(screen, 0);
            frame(&mut ui, &shell, 600);
            let date = if screen == Screen::Home { 0 } else { 1024 };
            assert_eq!(ui.header_date_progress(600), date);
            ui.activate(Action::Launch(app), 1000);
            assert_eq!(ui.header_date_progress(1000), date);
            let mut previous = date;
            for now in (1000..=1320).step_by(16) {
                frame(&mut ui, &shell, now);
                let value = ui.header_date_progress(now);
                assert!(value <= previous);
                previous = value;
            }
            assert_eq!(previous, 0);
            ui.activate(Action::Home, 1500);
            assert_eq!(ui.header_date_progress(1500), 0);
            for now in (1500..=1820).step_by(16) {
                frame(&mut ui, &shell, now);
                let value = ui.header_date_progress(now);
                assert!(value >= previous);
                previous = value;
            }
            assert_eq!(previous, date);
        }
    }
}
#[test]
fn internal_app_routes_keep_time_and_return_restores_the_launcher_date() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.navigate(Screen::Applications, 0);
    frame(&mut ui, &shell, 600);
    ui.activate(Action::Launch(AppId::Settings), 1000);
    assert_eq!(ui.header_date_progress(1000), 1024);
    assert!((1..1024).contains(&ui.header_date_progress(1080)));
    frame(&mut ui, &shell, 1400);
    assert_eq!(ui.header_date_progress(1400), 0);
    ui.navigate(Screen::Privacy, 1500);
    for now in [1500, 1580, 1900] {
        frame(&mut ui, &shell, now);
        assert_eq!(ui.header_date_progress(now), 0);
    }
    ui.activate(Action::Home, 2000);
    assert_eq!(ui.header_date_progress(2000), 0);
    assert!((1..1024).contains(&ui.header_date_progress(2080)));
    frame(&mut ui, &shell, 2400);
    assert_eq!(ui.header_date_progress(2400), 1024);
}

#[test]
fn launcher_paging_reverses_the_stamp_with_the_gesture_and_lock_clears_its_context() {
    for hand in gen_desktop::Handedness::ALL {
        for side in [Screen::Applications, Screen::Widgets] {
            let shell = Shell::new();
            let mut ui = UiState::new();
            ui.activate(Action::Handedness(hand), 0);
            ui.navigate(side, 1000);
            assert_eq!(ui.header_date_progress(1000), 0);
            assert!((1..1024).contains(&ui.header_date_progress(1040)));
            frame(&mut ui, &shell, 1400);
            assert_eq!(ui.header_date_progress(1400), 1024);
            ui.navigate(Screen::Home, 1500);
            assert_eq!(ui.header_date_progress(1500), 1024);
            frame(&mut ui, &shell, 1900);
            assert_eq!(ui.header_date_progress(1900), 0);
            ui.navigate(side, 2000);
            frame(&mut ui, &shell, 2400);
            ui.clear_private_view(2500);
            assert_eq!(ui.header_date_progress(2500), 0);
        }
    }
}

#[test]
fn interrupted_app_opening_retains_the_stamp_pose_and_reduced_motion_has_exact_endpoints() {
    for app in [AppId::Settings, AppId::Camera] {
        let shell = Shell::new();
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.navigate(Screen::Applications, 0);
        frame(&mut ui, &shell, 600);
        ui.activate(Action::Launch(app), 1000);
        frame(&mut ui, &shell, 1064);
        let before = ui.header_date_progress(1064);
        assert!((1..1024).contains(&before));
        ui.activate(Action::Home, 1064);
        assert_eq!(ui.header_date_progress(1064), before);
        frame(&mut ui, &shell, 1500);
        assert_eq!(ui.header_date_progress(1500), 1024);
        ui.activate(Action::ReducedMotion, 1600);
        ui.activate(Action::Launch(app), 1700);
        assert_eq!(ui.header_date_progress(1700), 0);
        ui.activate(Action::Home, 1800);
        assert_eq!(ui.header_date_progress(1800), 1024);
    }
}
