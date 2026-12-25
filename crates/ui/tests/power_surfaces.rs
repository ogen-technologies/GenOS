use gen_hal::KeyCode;
use gen_shell::Shell;
use gen_system::{
    power::{Action as PowerAction, AutoLock, Capabilities, Failure},
    setup::{BootPhase, Command as SetupCommand, Projection, Settings},
};
use gen_ui::{Action, Effect, Phase, PowerStage, Renderer, Screen, UiState, layout};

fn setup() -> (Shell, UiState) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.set_secure_storage(true);
    ui.set_power_capabilities(Capabilities::BOTH);
    ui.session_opened(100);
    (shell, ui)
}

#[test]
fn screen_lock_settings_save_through_the_authenticated_service_and_share_geometry() {
    let (shell, mut ui) = setup();
    ui.system_projection(
        Projection {
            phase: BootPhase::Ready,
            ..Projection::LOADING
        },
        200,
    );
    ui.navigate(Screen::Settings, 300);
    for i in 0..6 {
        ui.key(KeyCode::Down, 310 + i * 10);
    }
    let row = ui.settings_entry_target("security", 600).unwrap();
    assert_eq!(
        layout::hit(&ui, &shell, row.x + 120, row.y + 30),
        Some(Action::Navigate(Screen::Setting(
            gen_ui::settings::SettingsPage::Security
        )))
    );
    ui.activate(
        Action::Navigate(Screen::Setting(gen_ui::settings::SettingsPage::AutoLock)),
        700,
    );
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    Renderer::new(&mut cache)
        .unwrap()
        .render(&mut pixels, &mut ui, &shell, 1100);
    let row = ui.settings_entry_target("lock.300", 1200).unwrap();
    ui.pointer(row.x + 120, row.y + 30, Phase::Down, &shell, 1200);
    let effect = ui.pointer(row.x + 120, row.y + 30, Phase::Up, &shell, 1220);
    let mut expected = Settings::DEFAULT;
    expected.auto_lock = AutoLock::FiveMinutes;
    assert_eq!(effect, Some(Effect::System(SetupCommand::Save(expected))));
    assert_eq!(
        ui.system_settings().auto_lock,
        AutoLock::TwoMinutes,
        "only a successful service projection commits encrypted settings"
    );
    ui.key(KeyCode::Escape, 1250);
    ui.activate(Action::PowerMenu, 1300);
    assert_eq!(ui.power_stage(), Some(PowerStage::Menu));
}

#[test]
fn every_power_stage_fits_the_gpu_budget_and_reuses_the_sanitized_public_cover() {
    use gen_graphics::{Command, ImageId, MAX_COMMANDS, SceneFrame};
    use gen_ui::gpu_scene::SceneRenderer;
    let (shell, mut ui) = setup();
    let mut renderer = SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    ui.activate(Action::Launch(gen_app_contract::AppId::Notes), 200);
    renderer.render(&mut SceneFrame::new(&mut arena, 1), &mut ui, &shell, 600, 4);
    ui.activate(Action::PowerMenu, 700);
    let mut first = SceneFrame::new(&mut arena, 1);
    renderer.render(&mut first, &mut ui, &shell, 700, 4);
    assert!(first.commands().unwrap().iter().any(|c| matches!(
        c,
        Command::Begin {
            target: ImageId::SCENE,
            clear: 0
        }
    )));
    for (index, action) in [
        Action::PowerChoose(PowerAction::Restart),
        Action::PowerConfirm,
    ]
    .into_iter()
    .enumerate()
    {
        let now = 1000 + index as u64 * 1000;
        ui.activate(action, now);
        for offset in (0..=320).step_by(32) {
            let mut frame = SceneFrame::new(&mut arena, 1);
            renderer.render(&mut frame, &mut ui, &shell, now + offset, 4);
            assert!(!frame.commands().expect("bounded system cover").is_empty());
        }
    }
    ui.power_failed(Failure::ExternalPower, 3000);
    let mut frame = SceneFrame::new(&mut arena, 1);
    renderer.render(&mut frame, &mut ui, &shell, 3400, 4);
    assert!(frame.commands().is_ok());
    assert!(!ui.application_visible());
    assert_eq!(ui.open_task_count(), 0);
}
