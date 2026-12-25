use gen_shell::Shell;
use gen_system::graphics::Mode;
use gen_ui::{Action, CACHE_PIXELS, Effect, Modal, PIXELS, Renderer, UiState};
#[test]
fn profiles_preserve_accessibility_and_the_balanced_home_stops_decorative_redraws() {
    let mut ui = UiState::new();
    let shell = Shell::new();
    assert_eq!(ui.graphics_mode(), Mode::Maximum);
    assert!(!ui.reduced_motion());
    ui.activate(Action::GraphicsMode(Mode::Low), 0);
    assert!(ui.reduced_motion());
    assert!(!ui.prefers_reduced_motion());
    ui.activate(Action::GraphicsMode(Mode::Balanced), 0);
    assert!(!ui.reduced_motion());
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut memory).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 0);
    assert!(!ui.needs_frame(500));
    ui.activate(Action::ReducedMotion, 1000);
    assert!(ui.prefers_reduced_motion());
    ui.activate(Action::GraphicsMode(Mode::Low), 1000);
    ui.activate(Action::GraphicsMode(Mode::Maximum), 1000);
    assert!(ui.reduced_motion());
    let mut bytes = [0; gen_desktop::preferences::MAX_BYTES];
    let n = ui.encode_preferences(&mut bytes);
    assert!(
        gen_desktop::Desktop::decode_preferences(&bytes[..n])
            .unwrap()
            .1
    );
}
#[test]
fn secure_profile_changes_wait_for_the_authenticated_settings_ack() {
    use gen_system::setup::{BootPhase, Command, Projection, Settings};
    let mut ui = UiState::new();
    ui.system_projection(
        Projection {
            phase: BootPhase::Ready,
            settings: Settings {
                graphics: Mode::Balanced,
                ..Settings::DEFAULT
            },
            ..Projection::LOADING
        },
        0,
    );
    ui.open(Modal::Preferences, 10);
    let Some(Effect::System(Command::Save(settings))) =
        ui.activate(Action::GraphicsMode(Mode::Low), 400)
    else {
        panic!("secure profile did not request persistence")
    };
    assert_eq!(settings.graphics, Mode::Low);
    assert_eq!(ui.graphics_mode(), Mode::Balanced);
    ui.system_projection(
        Projection {
            phase: BootPhase::Ready,
            settings,
            ..Projection::LOADING
        },
        500,
    );
    assert_eq!(ui.graphics_mode(), Mode::Low);
    assert!(ui.reduced_motion());
    assert_eq!(ui.modal(), Some(Modal::Preferences));
}

#[test]
fn energy_control_waits_for_ack_preserves_preferences_and_restores_them_on_exit() {
    use gen_desktop::catalog::Control;
    use gen_system::setup::{BootPhase, Command, Projection, Settings};
    let mut ui = UiState::new();
    ui.system_projection(
        Projection {
            phase: BootPhase::Ready,
            ..Projection::LOADING
        },
        0,
    );
    let Some(Effect::System(Command::Save(saved))) =
        ui.activate(Action::Control(Control::EnergySaver), 10)
    else {
        panic!("energy save did not request persistence");
    };
    assert!(saved.energy_saver);
    assert!(!ui.energy_saver());
    assert_eq!(ui.activate(Action::Control(Control::EnergySaver), 20), None);
    ui.system_projection(
        Projection {
            phase: BootPhase::Ready,
            settings: saved,
            ..Projection::LOADING
        },
        30,
    );
    assert!(ui.energy_saver());
    assert_eq!(ui.presentation_hz(), 30);
    assert_eq!(ui.graphics_mode(), Mode::Balanced);
    assert_eq!(ui.preferred_graphics_mode(), Mode::Maximum);
    assert!(ui.reduced_motion());
    assert!(!ui.prefers_reduced_motion());
    let Some(Effect::System(Command::Save(restored))) =
        ui.activate(Action::Control(Control::EnergySaver), 40)
    else {
        panic!("energy exit did not request persistence");
    };
    assert_eq!(restored, Settings::DEFAULT);
    ui.system_projection(
        Projection {
            phase: BootPhase::Ready,
            settings: restored,
            ..Projection::LOADING
        },
        50,
    );
    assert!(!ui.energy_saver());
    assert_eq!(ui.graphics_mode(), Mode::Maximum);
    assert!(!ui.reduced_motion());
}
#[test]
fn low_and_balanced_remove_optical_draws_and_low_has_no_effective_blur() {
    use gen_graphics::{Command, Primitive, SceneFrame};
    let shell = Shell::new();
    for mode in Mode::ALL {
        let mut ui = UiState::new();
        ui.activate(Action::GraphicsMode(mode), 0);
        ui.navigate(gen_ui::Screen::Applications, 0);
        let mut commands = vec![Command::EMPTY; 8192];
        let mut frame = SceneFrame::new(&mut commands, 1);
        gen_ui::gpu_scene::SceneRenderer::default().render(&mut frame, &mut ui, &shell, 1000, 4);
        let mut optics = 0;
        for command in frame.commands().unwrap() {
            if let Command::Draw(d) = command {
                optics += usize::from(d.primitive == Primitive::Glass);
            }
            if mode == Mode::Low
                && let Command::Blur { radius, .. } = command
            {
                assert_eq!(*radius, 0);
            }
        }
        if mode == Mode::Maximum {
            assert!(optics > 0);
        } else {
            assert_eq!(optics, 0);
        }
    }
}

#[test]
fn low_sheets_sample_public_wallpaper_instead_of_unblurred_application_text() {
    use gen_graphics::{Command, ImageId, SceneFrame};
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.activate(Action::GraphicsMode(Mode::Low), 0);
    ui.navigate(gen_ui::Screen::Settings, 0);
    ui.open(Modal::Preferences, 0);
    let mut commands = vec![Command::EMPTY; 8192];
    let mut frame = SceneFrame::new(&mut commands, 1);
    gen_ui::gpu_scene::SceneRenderer::default().render(&mut frame, &mut ui, &shell, 1000, 4);
    assert!(frame.commands().unwrap().iter().any(|c| matches!(
        c,
        Command::Blur {
            source: ImageId::WALLPAPER,
            radius: 0,
            ..
        }
    )));
}
