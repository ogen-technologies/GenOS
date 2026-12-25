use gen_hal::{KeyCode, SystemButton};
use gen_shell::Shell;
use gen_system::{
    account::{Session, Status},
    credential::Method,
    locale::{KeyboardLayout, Language},
    setup::{BootPhase, Command, Projection, Settings, Stage},
};
use gen_ui::{Action, DeviceScreen, Effect, Phase, UiState};
fn projection(phase: BootPhase) -> Projection {
    Projection {
        cloud_available: true, // This fixture exercises a test identity provider.
        retry_after_seconds: 0,
        phase,
        settings: Settings::DEFAULT,
        method: Method::Pin,
        session: Session::Guest,
    }
}
fn tap(ui: &mut UiState, shell: &Shell, x: i32, y: i32) -> Option<Effect> {
    ui.pointer(x, y, Phase::Down, shell, 1000);
    ui.pointer(x, y, Phase::Up, shell, 1020)
}
fn tap_back(ui: &mut UiState, shell: &Shell) -> Option<Effect> {
    let r = gen_ui::layout::setup::back(ui.handedness());
    tap(ui, shell, r.x + r.w / 2, r.y + r.h / 2)
}
fn next(ui: &mut UiState) -> Option<Effect> {
    ui.key(KeyCode::Enter, 1200)
}
fn type_text(ui: &mut UiState, s: &str) {
    for c in s.chars() {
        assert_eq!(ui.key(KeyCode::Character(c), 1300), None);
    }
}
fn draw_pattern(ui: &mut UiState, shell: &Shell, at: u64) -> Option<Effect> {
    let nodes = [0, 1, 2, 5, 4, 3];
    let (x, y) = gen_ui::layout::setup::pattern_node(0);
    ui.pointer(x, y, Phase::Down, shell, at);
    for (i, node) in nodes.into_iter().enumerate().skip(1) {
        let (x, y) = gen_ui::layout::setup::pattern_node(node);
        ui.pointer(x, y, Phase::Move, shell, at + i as u64 * 20);
    }
    let (x, y) = gen_ui::layout::setup::pattern_node(3);
    ui.pointer(x, y, Phase::Up, shell, at + 140)
}
#[test]
fn installation_uses_only_the_pattern_and_unused_method_space_is_inert() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.system_projection(projection(BootPhase::FirstRun), 0);
    let glass = ui.desktop().appearance().glass;
    assert_eq!(
        (
            glass.refraction(),
            glass.transparency(),
            glass.concentration(),
            glass.border(),
            glass.tint()
        ),
        (90, 100, 75, 0, None),
        "the theme defaults apply before the first-installation wizard"
    );
    for _ in 0..4 {
        next(&mut ui);
    }
    assert_eq!(ui.setup_stage(), Some(Stage::Method));
    // There is one native method. The formerly occupied second row is inert.
    assert_eq!(tap(&mut ui, &shell, 200, 390), None);
    next(&mut ui);
    assert_eq!(ui.setup_stage(), Some(Stage::Credential));
    assert_eq!(
        next(&mut ui),
        None,
        "an empty pattern cannot provision storage"
    );
    draw_pattern(&mut ui, &shell, 1600);
    assert_eq!(ui.setup_stage(), Some(Stage::Confirm));
    assert!(matches!(
        draw_pattern(&mut ui, &shell, 2100),
        Some(Effect::System(Command::Provision(Method::Pattern, _)))
    ));
}

#[test]
fn wizard_moves_secrets_once_and_waits_for_durable_confirmation() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.system_projection(projection(BootPhase::FirstRun), 0);
    assert!(ui.session_covered());
    assert_eq!(ui.activate(Action::Home, 1), None);
    next(&mut ui);
    tap(&mut ui, &shell, 200, 355);
    assert_eq!(ui.language(), Language::English);
    next(&mut ui);
    tap(&mut ui, &shell, 200, 355);
    assert_eq!(ui.system_settings().keyboard, KeyboardLayout::Qwerty);
    next(&mut ui);
    tap(&mut ui, &shell, 200, 570);
    assert!(!ui.system_settings().hour_24);
    next(&mut ui);
    next(&mut ui);
    assert_eq!(ui.setup_stage(), Some(Stage::Credential));
    assert_eq!(draw_pattern(&mut ui, &shell, 1600), None);
    assert_eq!(ui.setup_stage(), Some(Stage::Confirm));
    let settings = ui.system_settings();
    assert_eq!(
        draw_pattern(&mut ui, &shell, 2100),
        Some(Effect::System(Command::Provision(
            Method::Pattern,
            settings
        )))
    );
    let (secret, previous) = ui.take_system_secrets();
    assert_eq!(secret.as_bytes(), [0, 1, 2, 5, 4, 3]);
    assert!(previous.as_bytes().is_empty());
    assert!(ui.take_system_secrets().0.as_bytes().is_empty());
    assert!(ui.session_covered());
    assert_eq!(next(&mut ui), None);
    ui.system_projection(
        Projection {
            settings,
            ..projection(BootPhase::Resume)
        },
        1500,
    );
    ui.setup_recovery(&[b'a'; 72]);
    next(&mut ui);
    type_text(&mut ui, "aaaaaa");
    next(&mut ui);
    assert_eq!(ui.setup_stage(), Some(Stage::Account));
    assert_eq!(
        tap(&mut ui, &shell, 200, gen_ui::HEIGHT as i32 - 80),
        Some(Effect::System(Command::Complete))
    );
    assert!(ui.session_covered());
    ui.system_projection(
        Projection {
            settings,
            ..projection(BootPhase::Ready)
        },
        2000,
    );
    assert!(!ui.session_covered());
    assert_eq!(ui.device_screen(), DeviceScreen::Session);
}
#[test]
fn physical_first_digit_and_power_cancellation_do_not_lose_or_retain_secrets() {
    let mut ui = UiState::new();
    ui.system_projection(projection(BootPhase::Locked), 0);
    // Default AZERTY: unshifted number-row must still enter a PIN digit.
    for code in [9, 8, 7, 6, 5, 4, 3, 2] {
        ui.key(KeyCode::Physical { code, modifiers: 0 }, 10);
    }
    assert_eq!(next(&mut ui), Some(Effect::Unlock));
    let (secret, _) = ui.take_system_secrets();
    assert_eq!(secret.as_bytes(), b"87654321");
    ui.system_projection(projection(BootPhase::Locked), 2000);
    type_text(&mut ui, "8765");
    assert_eq!(
        ui.system_button(SystemButton::Power, 2200),
        Some(Effect::Lock(true))
    );
    assert!(ui.take_system_secrets().0.as_bytes().is_empty());
    ui.system_projection(projection(BootPhase::Locked), 2250);
    assert!(ui.screen_off());
    ui.system_button(SystemButton::Power, 2300);
    assert_eq!(ui.device_screen(), DeviceScreen::Locked);
    next(&mut ui);
    assert_eq!(next(&mut ui), None);
}
#[test]
fn selected_keyboard_layout_survives_steps_fields_and_unlock() {
    use gen_ui::keyboard::{Key, layout as keys};
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.system_projection(projection(BootPhase::FirstRun), 0);
    next(&mut ui);
    next(&mut ui);
    tap(&mut ui, &shell, 200, 355); // Select QWERTY.
    next(&mut ui);
    tap(&mut ui, &shell, 200, 270); // Open the city search.
    let first_key = |ui: &UiState| keys::hit(ui.keyboard(), 32, keys::ROW_Y + 20).unwrap().0;
    assert_eq!(first_key(&ui), Key::Character('q'));

    let settings = ui.system_settings();
    ui.system_projection(
        Projection {
            settings,
            ..projection(BootPhase::Ready)
        },
        2000,
    );
    ui.open_search(2100);
    ui.pointer(32, keys::ROW_Y + 20, Phase::Down, &shell, 2500);
    ui.pointer(32, keys::ROW_Y + 20, Phase::Up, &shell, 2520);
    assert_eq!(ui.query().as_str(), "q");

    ui.system_projection(
        Projection {
            settings,
            method: Method::Passphrase,
            ..projection(BootPhase::Locked)
        },
        3000,
    );
    ui.key(KeyCode::Enter, 3100);
    assert_eq!(first_key(&ui), Key::Character('q'));
    ui.system_projection(
        Projection {
            settings,
            ..projection(BootPhase::Ready)
        },
        4000,
    );
    ui.open_search(4100);
    assert_eq!(first_key(&ui), Key::Character('q'));
}
#[test]
fn registration_is_direct_login_requests_a_code_and_unavailability_never_opens_home() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.system_projection(projection(BootPhase::Resume), 0);
    ui.setup_recovery(&[b'a'; 72]);
    next(&mut ui);
    type_text(&mut ui, "aaaaaa");
    next(&mut ui);
    tap(&mut ui, &shell, 200, 440);
    type_text(&mut ui, "alice");
    assert_eq!(
        next(&mut ui),
        Some(Effect::System(Command::Account(
            gen_system::account::Intent::Register
        )))
    );
    let (secret, address) = ui.take_system_secrets();
    assert!(secret.as_bytes().is_empty());
    assert_eq!(address.as_bytes(), b"alice@ogen-technologies.com");
    ui.account_status(Status::Unavailable, 2000);
    assert_eq!(ui.setup_stage(), Some(Stage::Account));
    assert!(ui.session_covered());
    assert_eq!(
        tap_back(&mut ui, &shell),
        Some(Effect::System(Command::Account(
            gen_system::account::Intent::Cancel
        )))
    );
    tap(&mut ui, &shell, 200, 365);
    assert_eq!(
        next(&mut ui),
        Some(Effect::System(Command::Account(
            gen_system::account::Intent::RequestCode
        )))
    );
    ui.account_status(Status::Unavailable, 2300);
    assert!(ui.session_covered());
}
#[test]
fn cancelled_or_failed_regional_settings_never_fall_into_installation() {
    let mut ui = UiState::new();
    ui.system_projection(projection(BootPhase::Ready), 0);
    ui.activate(Action::SystemSettings, 1);
    let shell = Shell::new();
    tap(&mut ui, &shell, 200, 355);
    assert_eq!(ui.language(), Language::English);
    next(&mut ui);
    next(&mut ui);
    assert!(matches!(
        next(&mut ui),
        Some(Effect::System(Command::Save(_)))
    ));
    ui.system_failed(2000);
    assert_eq!(ui.setup_stage(), Some(Stage::TimeZone));
    ui.key(KeyCode::Escape, 2100);
    ui.key(KeyCode::Escape, 2200);
    ui.key(KeyCode::Escape, 2300);
    assert!(!ui.session_covered());
    assert_eq!(ui.language(), Language::French);
}
#[test]
fn recovery_is_available_for_legacy_passphrase_vaults() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.system_projection(
        Projection {
            method: Method::Passphrase,
            ..projection(BootPhase::Locked)
        },
        3000,
    );
    tap(&mut ui, &shell, 200, gen_ui::HEIGHT as i32 - 60);
    assert_eq!(ui.setup_stage(), Some(Stage::RecoveryInput));
    assert!(ui.session_covered());
}
#[test]
fn a_verified_account_change_removes_previous_application_presentation() {
    let mut ui = UiState::new();
    ui.system_projection(projection(BootPhase::Ready), 0);
    ui.activate(Action::Launch(gen_app_contract::AppId::Notes), 100);
    ui.system_projection(
        Projection {
            session: Session::Account(gen_system::account::AccountId([4; 32])),
            ..projection(BootPhase::Ready)
        },
        1000,
    );
    assert!(!ui.application_visible());
    assert_eq!(ui.open_task_count(), 0);
    assert!(!ui.session_covered());
}

fn frame(ui: &mut UiState, shell: &Shell, now: u64) {
    let mut renderer = gen_ui::gpu_scene::SceneRenderer::default();
    let mut commands = vec![gen_graphics::Command::EMPTY; gen_graphics::MAX_COMMANDS];
    let mut scene = gen_graphics::SceneFrame::new(&mut commands, 1);
    renderer.render(&mut scene, ui, shell, now, 4);
    assert!(scene.commands().is_ok());
    gen_ui::gpu_scene::SceneRenderer::submitted(ui, now);
}
#[test]
fn setup_is_quiet_at_rest_and_keeps_its_animation_when_device_is_locked() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.system_projection(projection(BootPhase::FirstRun), 0);
    frame(&mut ui, &shell, 250);
    assert!(
        ui.needs_frame_at_interval(300, 8),
        "arrival must submit its final frame"
    );
    frame(&mut ui, &shell, 300);
    assert!(!ui.needs_frame_at_interval(900, 8));
    assert!(
        !ui.needs_frame_at_interval(2000, 8),
        "no hidden home pulse or second timer"
    );
    ui.system_button(SystemButton::Power, 2100);
    ui.system_projection(projection(BootPhase::FirstRun), 2200);
    ui.system_button(SystemButton::Power, 2250);
    ui.key(KeyCode::Enter, 2300);
    frame(&mut ui, &shell, 2310);
    assert!(
        ui.needs_frame_at_interval(2330, 8),
        "wizard animation has priority over static lock clock"
    );
    frame(&mut ui, &shell, 2600);
    assert!(!ui.needs_frame_at_interval(2700, 8));
}
#[test]
fn destructive_session_action_requires_confirmation_and_return_is_safe() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.system_projection(projection(BootPhase::Ready), 0);
    ui.activate(Action::Open(gen_ui::Modal::Account), 10);
    assert_eq!(tap(&mut ui, &shell, 200, 620), None);
    assert_eq!(ui.setup_stage(), Some(Stage::EndSession));
    tap_back(&mut ui, &shell);
    assert_eq!(ui.setup_stage(), Some(Stage::Account));
    tap(&mut ui, &shell, 200, 620);
    assert_eq!(
        next(&mut ui),
        Some(Effect::System(Command::EndGuestSession))
    );
    assert_eq!(
        next(&mut ui),
        None,
        "duplicate confirmation cannot enqueue a second command"
    );
    ui.system_projection(
        Projection {
            session: Session::Account(gen_system::account::AccountId([5; 32])),
            ..projection(BootPhase::Ready)
        },
        3000,
    );
    ui.activate(Action::Open(gen_ui::Modal::Account), 3100);
    assert_eq!(next(&mut ui), None, "generic continue must never sign out");
    ui.activate(Action::Open(gen_ui::Modal::Account), 3200);
    tap(&mut ui, &shell, 200, 290);
    assert_eq!(ui.setup_stage(), Some(Stage::EndSession));
    assert_eq!(next(&mut ui), Some(Effect::System(Command::SignOut)));
}
#[test]
fn account_end_confirmation_targets_follow_the_visible_stage_and_retire_on_return() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.system_projection(
        Projection {
            session: Session::Account(gen_system::account::AccountId([5; 32])),
            ..projection(BootPhase::Ready)
        },
        0,
    );
    ui.activate(Action::Open(gen_ui::Modal::Account), 10);
    let sign_out = ui
        .account_setup_targets(1000)
        .into_iter()
        .flatten()
        .find(|(name, _)| *name == "setup_sign-out")
        .unwrap()
        .1;
    ui.pointer(
        sign_out.x + sign_out.w / 2,
        sign_out.y + sign_out.h / 2,
        Phase::Down,
        &shell,
        1010,
    );
    ui.pointer(
        sign_out.x + sign_out.w / 2,
        sign_out.y + sign_out.h / 2,
        Phase::Up,
        &shell,
        1030,
    );
    assert_eq!(ui.setup_stage(), Some(Stage::EndSession));
    assert!(ui.account_setup_targets(1040).iter().all(Option::is_none));
    let targets = ui.account_setup_targets(1500);
    let primary = targets
        .iter()
        .flatten()
        .find(|(name, _)| *name == "setup_primary")
        .unwrap()
        .1;
    assert_eq!(
        primary,
        gen_ui::layout::setup::primary(ui.keyboard().progress(1500))
    );
    let back = targets
        .iter()
        .flatten()
        .find(|(name, _)| *name == "setup_back")
        .unwrap()
        .1;
    ui.pointer(
        back.x + back.w / 2,
        back.y + back.h / 2,
        Phase::Down,
        &shell,
        1600,
    );
    ui.pointer(
        back.x + back.w / 2,
        back.y + back.h / 2,
        Phase::Up,
        &shell,
        1620,
    );
    assert_eq!(ui.setup_stage(), Some(Stage::Account));
    assert!(
        !ui.account_setup_targets(2100)
            .iter()
            .flatten()
            .any(|(name, _)| *name == "setup_primary")
    );
    ui.system_button(SystemButton::Power, 2200);
    assert!(ui.account_setup_targets(2600).iter().all(Option::is_none));
}
#[test]
fn recovery_back_restores_keyboard_and_escape_hides_keyboard_first() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.system_projection(projection(BootPhase::Locked), 0);
    tap(&mut ui, &shell, 200, gen_ui::HEIGHT as i32 - 60);
    type_text(&mut ui, &"a".repeat(72));
    next(&mut ui);
    assert_eq!(ui.setup_stage(), Some(Stage::Method));
    tap_back(&mut ui, &shell);
    assert_eq!(ui.setup_stage(), Some(Stage::RecoveryInput));
    assert!(ui.keyboard().visible());
    ui.key(KeyCode::Escape, 2100);
    assert_eq!(ui.setup_stage(), Some(Stage::RecoveryInput));
    assert!(!ui.keyboard().visible());
    ui.key(KeyCode::Escape, 2200);
    assert_eq!(ui.setup_stage(), None);
    assert_eq!(ui.device_screen(), DeviceScreen::Locked);
}
#[test]
fn timezone_scroll_tracks_finger_has_inertia_and_never_selects_on_drag() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.system_projection(projection(BootPhase::FirstRun), 0);
    for _ in 0..3 {
        next(&mut ui);
    }
    let selected = ui.system_settings().timezone;
    frame(&mut ui, &shell, 1500);
    ui.pointer(200, 500, Phase::Down, &shell, 1600);
    ui.pointer(200, 420, Phase::Move, &shell, 1640);
    ui.pointer(200, 350, Phase::Move, &shell, 1680);
    ui.pointer(200, 350, Phase::Up, &shell, 1690);
    assert_eq!(ui.system_settings().timezone, selected);
    assert!(ui.animating(1700));
    frame(&mut ui, &shell, 1900);
    assert!(!ui.animating(1950));
    tap(&mut ui, &shell, 200, 270);
    type_text(&mut ui, "New York");
    ui.key(KeyCode::Escape, 2100);
    frame(&mut ui, &shell, 2500);
    tap(&mut ui, &shell, 200, 328);
    assert_eq!(ui.system_settings().timezone.name(), "America/New_York");
}
#[test]
fn expired_email_code_returns_to_a_resendable_sign_in_without_authenticating() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.system_projection(projection(BootPhase::Ready), 0);
    ui.activate(Action::Open(gen_ui::Modal::Account), 10);
    tap(&mut ui, &shell, 200, 365);
    type_text(&mut ui, "alice");
    next(&mut ui);
    ui.take_system_secrets();
    ui.account_status(Status::CodeSent, 2000);
    type_text(&mut ui, "123456");
    assert_eq!(
        next(&mut ui),
        Some(Effect::System(Command::Account(
            gen_system::account::Intent::VerifyCode
        )))
    );
    ui.take_system_secrets();
    ui.account_status(Status::Expired, 3000);
    assert!(ui.session_covered());
    assert_eq!(
        next(&mut ui),
        Some(Effect::System(Command::Account(
            gen_system::account::Intent::RequestCode
        )))
    );
}
#[test]
fn supervisor_retry_delay_is_visible_and_waking_does_not_bypass_it() {
    let mut ui = UiState::new();
    ui.system_projection(
        Projection {
            retry_after_seconds: 4,
            ..projection(BootPhase::Locked)
        },
        1000,
    );
    assert_eq!(ui.authentication_retry_seconds(1000), 4);
    ui.key(KeyCode::Character('8'), 1100);
    assert_eq!(ui.device_screen(), DeviceScreen::Locked);
    ui.system_button(SystemButton::Power, 1200);
    ui.system_button(SystemButton::Power, 1300);
    assert_eq!(ui.authentication_retry_seconds(1300), 4);
    ui.key(KeyCode::Enter, 4900);
    assert_eq!(ui.device_screen(), DeviceScreen::Locked);
    ui.key(KeyCode::Enter, 5000);
    assert_eq!(ui.device_screen(), DeviceScreen::Challenge);
}
#[test]
fn legacy_pin_feedback_clears_immediately_and_release_cannot_activate_another_key() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.system_projection(projection(BootPhase::Locked), 0);
    next(&mut ui);
    type_text(&mut ui, "12345678");
    frame(&mut ui, &shell, 1500);
    ui.pointer(136, 584, Phase::Down, &shell, 1600);
    assert!(ui.needs_frame(1600));
    frame(&mut ui, &shell, 1610);
    ui.pointer(136, 584, Phase::Up, &shell, 1620);
    assert!(ui.needs_frame(1620));
    assert_eq!(ui.key(KeyCode::Enter, 1700), None);
    assert_eq!(ui.setup_stage(), Some(Stage::Credential));
    // Down just outside the second key, then slide into it by less than slop.
    ui.pointer(190, 350, Phase::Down, &shell, 1800);
    ui.pointer(204, 350, Phase::Up, &shell, 1820);
    type_text(&mut ui, "1234567");
    assert_eq!(ui.key(KeyCode::Enter, 1900), None);
    assert_eq!(ui.setup_stage(), Some(Stage::Credential));
}
