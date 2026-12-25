use gen_app_contract::AppId;
use gen_graphics::{Command, ImageId, MAX_COMMANDS, SceneFrame};
use gen_hal::{KeyCode, SystemButton};
use gen_shell::Shell;
use gen_ui::{Action, DeviceScreen, Effect, Phase, Renderer, Screen, UiState};

fn setup(secure: bool) -> (Shell, UiState) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.set_secure_storage(secure);
    (shell, ui)
}
fn frame(
    renderer: &mut gen_ui::gpu_scene::SceneRenderer,
    ui: &mut UiState,
    shell: &Shell,
    now: u64,
) -> Vec<Command> {
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut arena, 1);
    renderer.render(&mut frame, ui, shell, now, 4);
    let commands = frame.commands().unwrap().to_vec();
    gen_ui::gpu_scene::SceneRenderer::submitted(ui, now);
    commands
}

#[test]
fn side_button_locks_clears_private_state_and_wakes_without_authenticating() {
    let (shell, mut ui) = setup(true);
    ui.open_search(0);
    ui.activate(Action::Character('s'), 500);
    ui.activate(Action::Launch(AppId::Notes), 600);
    assert_eq!(
        ui.system_button(SystemButton::Power, 900),
        Some(Effect::Lock(true))
    );
    assert_eq!(ui.device_screen(), DeviceScreen::Off);
    assert_eq!(ui.open_task_count(), 0);
    assert!(ui.query().as_str().is_empty());
    assert!(!ui.keyboard().visible());
    assert!(!ui.application_visible());
    assert_eq!(ui.key(KeyCode::Enter, 1000), None);
    assert_eq!(ui.pointer(240, 600, Phase::Down, &shell, 1100), None);
    ui.lock_prompt(1200); // delayed supervisor acknowledgement must not wake
    assert!(ui.screen_off());
    assert_eq!(ui.system_button(SystemButton::Power, 1300), None);
    assert_eq!(ui.device_screen(), DeviceScreen::Locked);
    for action in [
        Action::Home,
        Action::ResumeTask(AppId::Notes),
        Action::Launch(AppId::Phone),
        Action::Lock(false),
        Action::Unlock,
    ] {
        assert_eq!(ui.activate(action, 1400), None);
        assert_eq!(ui.device_screen(), DeviceScreen::Locked);
    }
    assert!(ui.command("ui home", 1450));
    assert!(ui.command("ui search", 1450));
    assert_eq!(ui.device_screen(), DeviceScreen::Locked);
    assert_eq!(ui.key(KeyCode::Enter, 1500), None);
    assert_eq!(ui.device_screen(), DeviceScreen::Challenge);
    assert!(ui.keyboard().visible());
    ui.key(KeyCode::Character('x'), 1600);
    assert_eq!(ui.key(KeyCode::Enter, 1650), Some(Effect::Unlock));
    assert!(
        ui.session_covered(),
        "submitting never authenticates locally"
    );
    ui.session_opened(1700);
    assert_eq!(ui.device_screen(), DeviceScreen::Session);
    assert_eq!(ui.screen(), Screen::Home);
    assert_eq!(ui.modal(), None);
}

#[test]
fn a_second_lock_cancels_the_challenge_and_erases_its_secret() {
    let (_, mut ui) = setup(true);
    ui.lock_prompt(0);
    ui.key(KeyCode::Character('x'), 10);
    assert_eq!(ui.device_screen(), DeviceScreen::Challenge);
    assert_eq!(
        ui.system_button(SystemButton::Power, 20),
        Some(Effect::Lock(true))
    );
    ui.lock_prompt(30);
    assert!(ui.screen_off());
    let mut secret = [0; 128];
    assert_eq!(ui.take_secret(&mut secret), 0);
    ui.system_button(SystemButton::Power, 40);
    assert_eq!(ui.device_screen(), DeviceScreen::Locked);
    ui.key(KeyCode::Character('x'), 50);
    assert_eq!(ui.key(KeyCode::Enter, 60), Some(Effect::Unlock));
    assert_eq!(ui.key(KeyCode::Escape, 70), Some(Effect::Lock(true)));
    assert_eq!(ui.device_screen(), DeviceScreen::Locked);
    assert_eq!(ui.take_secret(&mut secret), 0);
}

#[test]
fn local_development_unlock_is_explicit_and_swipes_cannot_bypass_the_vault() {
    for secure in [false, true] {
        let (shell, mut ui) = setup(secure);
        ui.lock_prompt(0);
        ui.pointer(240, 650, Phase::Down, &shell, 100);
        assert_eq!(ui.pointer(240, 520, Phase::Cancel, &shell, 200), None);
        assert_eq!(ui.device_screen(), DeviceScreen::Locked);
        ui.pointer(240, 650, Phase::Down, &shell, 300);
        assert_eq!(
            ui.pointer(240, 520, Phase::Up, &shell, 400),
            if secure { None } else { Some(Effect::Unlock) }
        );
        assert_eq!(
            ui.device_screen(),
            if secure {
                DeviceScreen::Challenge
            } else {
                DeviceScreen::Opening
            }
        );
        assert_eq!(ui.keyboard().visible(), secure);
        ui.lock_prompt(500); // unavailable/failed request must allow another attempt
        assert_eq!(
            ui.device_screen(),
            if secure {
                DeviceScreen::Challenge
            } else {
                DeviceScreen::Locked
            }
        );
    }
}

#[test]
fn sleeping_has_no_private_pixels_no_keyboard_and_no_animation_wakeups() {
    let (shell, mut ui) = setup(true);
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    ui.open_search(0);
    renderer.render(&mut pixels, &mut ui, &shell, 500);
    assert!(pixels.iter().any(|p| *p != 0));
    ui.system_button(SystemButton::Power, 600);
    renderer.render(&mut pixels, &mut ui, &shell, 600);
    assert!(pixels.iter().all(|p| *p == 0));
    assert!(!ui.animating(700));
    assert!(!ui.needs_frame(60_000));
    ui.system_button(SystemButton::Power, 61_000);
    renderer.render(&mut pixels, &mut ui, &shell, 61_000);
    assert!(pixels.iter().any(|p| *p != 0));
    assert_eq!(ui.device_screen(), DeviceScreen::Locked);
}

#[test]
fn gpu_lock_erases_cached_applications_and_outputs_only_black_until_wake() {
    let (shell, mut ui) = setup(true);
    let mut renderer = gen_ui::gpu_scene::SceneRenderer::default();
    ui.activate(Action::Launch(AppId::Notes), 0);
    frame(&mut renderer, &mut ui, &shell, 400);
    ui.activate(Action::Home, 500);
    frame(&mut renderer, &mut ui, &shell, 900);
    ui.system_button(SystemButton::Power, 1000);
    let commands = frame(&mut renderer, &mut ui, &shell, 1000);
    for id in [3, 6, 7, 9, 10, 11, 12, 13, 14] {
        assert!(commands.contains(&Command::Begin {
            target: ImageId(id),
            clear: 0
        }));
    }
    assert_eq!(
        commands.last(),
        Some(&Command::Begin {
            target: ImageId::OUTPUT,
            clear: 0
        })
    );
    assert!(
        !commands
            .iter()
            .any(|c| matches!(c, Command::Draw(_) | Command::Blur { .. }))
    );
    ui.system_button(SystemButton::Power, 1200);
    let commands = frame(&mut renderer, &mut ui, &shell, 1200);
    assert!(
        !commands
            .iter()
            .any(|c| matches!(c, Command::Draw(d) if [3,6,9,10,11,12,13,14].contains(&d.image.0)))
    );
}
