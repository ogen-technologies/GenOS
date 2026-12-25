use gen_hal::{KeyCode, SystemButton};
use gen_shell::Shell;
use gen_system::{
    account::Session,
    credential::Method,
    setup::{BootPhase, Projection, Settings, Stage},
};
use gen_ui::{Effect, Phase, Renderer, UiState};

fn projection(phase: BootPhase) -> Projection {
    Projection {
        phase,
        settings: Settings::DEFAULT,
        method: Method::Pin,
        session: Session::Guest,
        retry_after_seconds: 0,
        cloud_available: false,
    }
}
fn frame(ui: &mut UiState, now: u64) -> Vec<u32> {
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    let mut pixels = vec![0; gen_ui::PIXELS];
    renderer.render(&mut pixels, ui, &Shell::new(), now);
    pixels
}
fn tap(ui: &mut UiState, x: i32, y: i32, now: u64) -> Option<Effect> {
    ui.pointer(x, y, Phase::Down, &Shell::new(), now);
    ui.pointer(x, y, Phase::Up, &Shell::new(), now + 20)
}
fn recovery(code: u8) -> UiState {
    let mut ui = UiState::new();
    ui.system_projection(projection(BootPhase::Resume), 0);
    ui.setup_recovery(&[code; 72]);
    ui
}
#[test]
fn reverse_preserves_the_current_page_positions_and_chrome_stays_anchored() {
    let mut ui = UiState::new();
    ui.system_projection(projection(BootPhase::FirstRun), 0);
    let before = frame(&mut ui, 400);
    ui.key(KeyCode::Enter, 1000);
    let moving = frame(&mut ui, 1080);
    assert_eq!(&before[..64 * 480], &moving[..64 * 480]);
    ui.key(KeyCode::Escape, 1080);
    let reversed = frame(&mut ui, 1080);
    assert_eq!(
        &moving[122 * 480..660 * 480],
        &reversed[122 * 480..660 * 480]
    );
    frame(&mut ui, 1500);
    assert_eq!(ui.setup_stage(), Some(Stage::Welcome));
    assert!(!ui.needs_frame(1600));
}
#[test]
fn outgoing_recovery_material_is_not_retained_in_animation() {
    let mut a = recovery(b'a');
    let mut b = recovery(b'b');
    assert_ne!(frame(&mut a, 400), frame(&mut b, 400));
    a.key(KeyCode::Enter, 1000);
    b.key(KeyCode::Enter, 1000);
    assert_eq!(frame(&mut a, 1080), frame(&mut b, 1080));
    assert_eq!(frame(&mut a, 1400), frame(&mut b, 1400));
}
#[test]
fn secret_hex_input_never_keeps_a_character_preview() {
    let mut ui = recovery(b'a');
    ui.key(KeyCode::Enter, 1000);
    frame(&mut ui, 1400);
    assert_eq!(
        ui.keyboard().context().kind,
        gen_ui::keyboard::InputKind::Hex
    );
    assert!(ui.keyboard().context().sensitive);
    let (_, r) = ui.keyboard().key_at(10).unwrap();
    ui.pointer(
        r.x + r.w / 2,
        r.y + r.h / 2,
        Phase::Down,
        &Shell::new(),
        1500,
    );
    assert!(ui.keyboard().preview(1500).is_none());
    ui.pointer(r.x + r.w / 2, r.y + r.h / 2, Phase::Up, &Shell::new(), 1520);
    assert!(ui.keyboard().preview(1530).is_none());
    ui.system_button(SystemButton::Power, 1600);
    assert!(!ui.keyboard().focused());
    assert!(ui.take_system_secrets().0.as_bytes().is_empty());
}
#[test]
fn cloud_unavailability_is_known_before_input_and_guest_completion_is_single_use() {
    let mut ui = recovery(b'a');
    ui.key(KeyCode::Enter, 1000);
    for c in "aaaaaa".chars() {
        ui.key(KeyCode::Character(c), 1400);
    }
    ui.key(KeyCode::Enter, 1500);
    frame(&mut ui, 1900);
    assert_eq!(ui.setup_stage(), Some(Stage::Account));
    assert_eq!(tap(&mut ui, 200, 365, 2000), None);
    assert!(!ui.keyboard().visible());
    assert_eq!(tap(&mut ui, 200, 440, 2100), None);
    assert!(!ui.keyboard().visible());
    assert_eq!(
        tap(&mut ui, 200, gen_ui::HEIGHT as i32 - 80, 2200),
        Some(Effect::System(gen_system::setup::Command::Complete))
    );
    assert_eq!(ui.key(KeyCode::Enter, 2300), None);
    assert!(ui.session_covered());
    ui.system_projection(projection(BootPhase::Ready), 2400);
    assert!(!ui.session_covered());
    assert!(ui.animating(2500));
    frame(&mut ui, 2680);
    assert!(!ui.animating(2700));
}
#[test]
fn duplicate_projection_preserves_draft_and_cannot_cancel_a_touch_into_the_next_page() {
    let mut ui = UiState::new();
    let p = projection(BootPhase::FirstRun);
    ui.system_projection(p, 0);
    ui.key(KeyCode::Enter, 1000);
    frame(&mut ui, 1400);
    tap(&mut ui, 200, 355, 1500);
    ui.system_projection(p, 1600);
    assert_eq!(ui.setup_stage(), Some(Stage::Language));
    assert_eq!(ui.language(), gen_system::locale::Language::English);
    ui.pointer(200, 355, Phase::Down, &Shell::new(), 1700);
    ui.key(KeyCode::Enter, 1710);
    assert_eq!(ui.pointer(200, 355, Phase::Up, &Shell::new(), 1730), None);
    assert_eq!(
        ui.system_settings().keyboard,
        gen_system::locale::KeyboardLayout::Azerty
    );
}
#[test]
fn keyboard_retracts_progressively_and_can_be_reopened_without_a_jump() {
    let mut ui = recovery(b'a');
    ui.key(KeyCode::Enter, 1000);
    frame(&mut ui, 1400);
    ui.key(KeyCode::Escape, 1500);
    let p = ui.keyboard().progress(1580);
    assert!(p > 0 && p < 1024);
    assert!(!ui.keyboard().visible());
    frame(&mut ui, 1800);
    assert_eq!(ui.keyboard().progress(1800), 0);
    assert_eq!(ui.setup_stage(), Some(Stage::RecoveryConfirm));
    tap(&mut ui, 200, 306, 1900);
    assert!(ui.keyboard().visible());
    assert!(ui.keyboard().context().sensitive);
    assert!(ui.keyboard().progress(2000) > 0);
}
