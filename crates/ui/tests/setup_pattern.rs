use gen_hal::KeyCode;
use gen_shell::Shell;
use gen_system::{
    credential::Method,
    setup::{BootPhase, Projection, Stage},
};
use gen_ui::{Effect, Phase, UiState, layout::setup as g};
#[test]
fn pattern_unlock_owns_the_contact_and_submits_exactly_once_after_a_complete_release() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.system_projection(
        Projection {
            phase: BootPhase::Locked,
            method: Method::Pattern,
            ..Projection::LOADING
        },
        0,
    );
    ui.key(KeyCode::Enter, 100);
    assert_eq!(ui.setup_stage(), Some(Stage::Credential));
    assert!(!ui.keyboard().visible());
    let (a, b) = g::pattern_node(0);
    ui.pointer(a, b, Phase::Down, &shell, 500);
    let (a, b) = g::pattern_node(2);
    ui.pointer(a, b, Phase::Move, &shell, 520);
    ui.pointer(a, b, Phase::Cancel, &shell, 530);
    assert!(ui.take_system_secrets().0.as_bytes().is_empty());
    let (a, b) = g::pattern_node(0);
    ui.pointer(a, b, Phase::Down, &shell, 800);
    for (n, at) in [(2, 820), (5, 840), (3, 860)] {
        let (a, b) = g::pattern_node(n);
        assert_eq!(ui.pointer(a, b, Phase::Move, &shell, at), None);
    }
    let (a, b) = g::pattern_node(3);
    assert_eq!(
        ui.pointer(a, b, Phase::Up, &shell, 880),
        Some(Effect::Unlock)
    );
    assert_eq!(ui.take_system_secrets().0.as_bytes(), [0, 1, 2, 5, 4, 3]);
    assert_eq!(ui.pointer(a, b, Phase::Up, &shell, 900), None);
    assert!(ui.take_system_secrets().0.as_bytes().is_empty());
    assert!(ui.session_covered());
}
