use gen_hal::{KeyCode, SystemButton};
use gen_shell::Shell;
use gen_system::{
    power::{Action as PowerAction, Capabilities, Failure, Request},
    setup::{BootPhase, Projection},
};
use gen_ui::{Action, DeviceScreen, Effect, Phase, PowerStage, Renderer, UiState};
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
fn public_menu_does_not_unlock_cancel_authentication_or_defeat_idle_lock() {
    let (_, mut ui) = setup();
    assert_eq!(ui.system_button(SystemButton::PowerMenu, 200), None);
    assert!(ui.session_covered());
    assert_eq!(
        ui.activate(Action::Launch(gen_app_contract::AppId::Notes), 300),
        None
    );
    assert_eq!(ui.poll_device(120_301), Some(Effect::Lock(true)));
    assert!(ui.screen_off());
    assert_eq!(ui.system_button(SystemButton::PowerMenu, 120_400), None);
    ui.activate(Action::PowerCancel, 120_500);
    assert_eq!(ui.device_screen(), DeviceScreen::Locked);
    assert_eq!(ui.activate(Action::Unlock, 120_501), None);
}
fn render(ui: &mut UiState, shell: &Shell, now: u64) {
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    Renderer::new(&mut cache)
        .unwrap()
        .render(&mut pixels, ui, shell, now);
}
fn confirmed(ui: &mut UiState, now: u64) -> Request {
    assert_eq!(ui.activate(Action::PowerMenu, now), None);
    assert_eq!(ui.activate(Action::PowerConfirm, now + 1), None);
    ui.activate(Action::PowerChoose(PowerAction::Shutdown), now + 2);
    let Some(Effect::Power(request)) = ui.activate(Action::PowerConfirm, now + 3) else {
        panic!("no confirmed request")
    };
    request
}
#[test]
fn power_requires_confirmation_a_matching_service_ack_and_a_public_frame_before_one_handoff() {
    let (shell, mut ui) = setup();
    ui.open_search(200);
    ui.activate(Action::Character('x'), 220);
    let request = confirmed(&mut ui, 300);
    assert!(ui.query().as_str().is_empty());
    assert!(!ui.keyboard().visible());
    assert!(ui.session_covered());
    assert_eq!(ui.activate(Action::PowerConfirm, 304), None);
    assert_eq!(ui.activate(Action::PowerCancel, 305), None);
    assert_eq!(ui.key(KeyCode::Enter, 306), None);
    ui.power_prepared(
        Request {
            id: request.id + 1,
            ..request
        },
        400,
    );
    render(&mut ui, &shell, 700);
    assert_eq!(ui.take_power_handoff(700), None);
    ui.power_prepared(request, 710);
    assert_eq!(ui.take_power_handoff(711), None);
    render(&mut ui, &shell, 720);
    assert_eq!(ui.take_power_handoff(720), Some(request));
    assert_eq!(ui.take_power_handoff(721), None);
    ui.power_failed(Failure::Firmware, 730);
    assert_eq!(
        ui.power_stage(),
        Some(PowerStage::Failed(Failure::Firmware))
    );
    ui.activate(Action::PowerCancel, 740);
    assert_eq!(ui.device_screen(), DeviceScreen::Locked);
    assert_eq!(ui.activate(Action::Unlock, 741), None);
}
#[test]
fn stale_or_timed_out_power_completions_cannot_arm_a_later_request() {
    let (_, mut ui) = setup();
    let old = confirmed(&mut ui, 200);
    ui.poll_device(10_300);
    assert!(matches!(ui.power_stage(), Some(PowerStage::Failed(_))));
    ui.activate(Action::PowerCancel, 10_400);
    let new = confirmed(&mut ui, 10_500);
    assert_ne!(old.id, new.id);
    ui.power_prepared(old, 10_600);
    ui.power_request_failed(old, Failure::Firmware, 10_610);
    assert_eq!(
        ui.power_stage(),
        Some(PowerStage::Preparing(PowerAction::Shutdown))
    );
    assert_eq!(ui.take_power_handoff(11_000), None);
}
#[test]
fn unavailable_hardware_never_emits_a_power_intent_and_menu_preserves_session() {
    let (_, mut ui) = setup();
    ui.set_power_capabilities(Capabilities::NONE);
    assert_eq!(ui.system_button(SystemButton::PowerMenu, 200), None);
    ui.activate(Action::PowerChoose(PowerAction::Shutdown), 300);
    assert_eq!(ui.power_stage(), Some(PowerStage::Menu));
    assert_eq!(ui.activate(Action::PowerConfirm, 310), None);
    ui.key(KeyCode::Escape, 400);
    assert!(!ui.power_visible());
    assert_eq!(ui.device_screen(), DeviceScreen::Session);
}
#[test]
fn pointer_cancel_and_drag_cannot_confirm_an_inherited_or_stationary_capture() {
    let (shell, mut ui) = setup();
    ui.activate(Action::PowerMenu, 200);
    render(&mut ui, &shell, 500);
    ui.pointer(156, 312, Phase::Down, &shell, 510);
    ui.pointer(156, 312, Phase::Up, &shell, 520);
    assert_eq!(
        ui.power_stage(),
        Some(PowerStage::Confirm(PowerAction::Shutdown))
    );
    assert_eq!(ui.pointer(240, 410, Phase::Up, &shell, 530), None);
    render(&mut ui, &shell, 800);
    ui.pointer(240, 410, Phase::Down, &shell, 810);
    ui.pointer(300, 410, Phase::Move, &shell, 820);
    assert_eq!(ui.pointer(240, 410, Phase::Up, &shell, 830), None);
    ui.pointer(240, 410, Phase::Down, &shell, 840);
    ui.pointer(240, 410, Phase::Cancel, &shell, 850);
    assert_eq!(ui.pointer(240, 410, Phase::Up, &shell, 860), None);
    assert_eq!(
        ui.power_stage(),
        Some(PowerStage::Confirm(PowerAction::Shutdown))
    );
}
#[test]
fn idle_lock_erases_input_and_double_tap_wakes_only_the_public_cover() {
    let (shell, mut ui) = setup();
    ui.open_search(200);
    ui.activate(Action::Character('x'), 300);
    assert_eq!(ui.poll_device(119_999), None);
    assert_eq!(ui.poll_device(120_301), Some(Effect::Lock(true)));
    assert!(ui.screen_off());
    assert!(ui.query().as_str().is_empty());
    for at in [121_000, 121_200] {
        assert_eq!(ui.pointer(240, 400, Phase::Down, &shell, at), None);
        assert_eq!(ui.pointer(240, 400, Phase::Up, &shell, at + 20), None);
    }
    assert_eq!(ui.device_screen(), DeviceScreen::Locked);
    assert!(ui.session_covered());
    assert_eq!(ui.activate(Action::Unlock, 121_300), None);
}
#[test]
fn first_installation_can_sleep_and_resume_without_demanding_a_nonexistent_credential() {
    let (_, mut ui) = setup();
    let p = Projection {
        phase: BootPhase::FirstRun,
        ..Projection::LOADING
    };
    ui.system_projection(p, 200);
    ui.system_button(SystemButton::Power, 300);
    assert!(ui.screen_off());
    ui.system_projection(p, 400);
    assert!(ui.screen_off());
    assert_eq!(ui.key(KeyCode::Enter, 450), None);
    assert_eq!(ui.system_button(SystemButton::Power, 500), None);
    assert_eq!(ui.device_screen(), DeviceScreen::Session);
    assert!(ui.setup_stage().is_some());
    assert_eq!(
        ui.activate(Action::PowerMenu, 600),
        Some(Effect::Lock(true))
    );
}

#[test]
fn power_menu_cancels_challenge_and_in_flight_authentication_without_unlocking() {
    for (secure, submit) in [(true, false), (true, true), (false, true)] {
        let (_, mut ui) = setup();
        ui.set_secure_storage(secure);
        ui.lock_prompt(200);
        if secure {
            ui.key(KeyCode::Character('x'), 220);
            assert_eq!(ui.device_screen(), DeviceScreen::Challenge);
            if submit {
                assert_eq!(ui.key(KeyCode::Enter, 230), Some(Effect::Unlock));
            }
        } else {
            assert_eq!(ui.key(KeyCode::Enter, 230), Some(Effect::Unlock));
            assert_eq!(ui.device_screen(), DeviceScreen::Opening);
        }
        assert_eq!(ui.open_power_menu(240), Some(Effect::Lock(true)));
        assert_eq!(ui.device_screen(), DeviceScreen::Locked);
        let mut secret = [0; 128];
        assert_eq!(ui.take_secret(&mut secret), 0);
        ui.activate(Action::PowerCancel, 250);
        assert_eq!(ui.device_screen(), DeviceScreen::Locked);
        if secure {
            assert_eq!(ui.activate(Action::Unlock, 260), None);
        }
    }
}

#[test]
fn public_power_cover_reuses_frost_but_erases_private_surfaces() {
    use gen_graphics::{Command, ImageId, MAX_COMMANDS, SceneFrame};
    use gen_ui::{Screen, gpu_scene::SceneRenderer};
    for mode in [
        gen_system::graphics::Mode::Maximum,
        gen_system::graphics::Mode::Balanced,
        gen_system::graphics::Mode::Low,
    ] {
        for screen in [Screen::Home, Screen::Applications, Screen::Widgets] {
            let (shell, mut ui) = setup();
            ui.activate(Action::GraphicsMode(mode), 150);
            ui.navigate(screen, 160);
            let mut renderer = SceneRenderer::default();
            let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
            renderer.render(
                &mut SceneFrame::new(&mut commands, 1),
                &mut ui,
                &shell,
                1000,
                4,
            );
            let blurs = renderer.blurs;
            ui.system_button(SystemButton::PowerMenu, 1100);
            // A rejected submission must not commit clears or cache validity.
            let checkpoint = renderer.clone();
            for _ in 0..2 {
                let mut frame = SceneFrame::new(&mut commands, 1);
                renderer.render(&mut frame, &mut ui, &shell, 1200, 4);
                let list = frame.commands().unwrap();
                for target in [ImageId::SCENE, ImageId::MODAL, ImageId::BLUR_SCRATCH] {
                    assert!(list.iter().any(
                        |c| matches!(c, Command::Begin { target: t, clear: 0 } if *t == target)
                    ));
                }
                assert!(!list.iter().any(|c| matches!(
                    c,
                    Command::Blur {
                        source: ImageId::WALLPAPER,
                        ..
                    }
                )));
                assert_eq!(renderer.blurs, blurs);
                renderer = checkpoint.clone();
            }
            renderer.render(
                &mut SceneFrame::new(&mut commands, 1),
                &mut ui,
                &shell,
                1400,
                4,
            );
            ui.activate(Action::PowerCancel, 1500);
            renderer.render(
                &mut SceneFrame::new(&mut commands, 1),
                &mut ui,
                &shell,
                1800,
                4,
            );
            assert_eq!(renderer.blurs, blurs);
            // Full invalidation must still rebuild resources after GPU loss.
            renderer.invalidate();
            renderer.render(
                &mut SceneFrame::new(&mut commands, 2),
                &mut ui,
                &shell,
                1900,
                4,
            );
            assert_eq!(renderer.blurs, blurs + 1);
        }
    }
}
