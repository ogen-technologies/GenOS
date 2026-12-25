use gen_shell::Shell;
use gen_ui::{Phase, Screen, UiState};

#[test]
fn captured_diagonal_swipe_commits_using_the_same_axis_as_the_visible_drag() {
    let shell = Shell::new();
    for (start, end, expected) in [
        ((390, 420), (150, 580), Screen::Applications),
        ((90, 420), (330, 580), Screen::Widgets),
    ] {
        let mut ui = UiState::new();
        ui.pointer(start.0, start.1, Phase::Down, &shell, 0);
        ui.pointer(end.0, end.1, Phase::Move, &shell, 150);
        assert!(ui.page_offset(150).abs() >= 200);
        ui.pointer(end.0, end.1, Phase::Up, &shell, 170);
        assert_eq!(ui.screen(), expected);
    }
}
#[test]
fn home_small_vertical_jitter_does_not_steal_a_later_horizontal_swipe() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.pointer(380, 460, Phase::Down, &shell, 0);
    ui.pointer(378, 470, Phase::Move, &shell, 20);
    ui.pointer(170, 500, Phase::Move, &shell, 140);
    ui.pointer(170, 500, Phase::Up, &shell, 150);
    assert_eq!(ui.screen(), Screen::Applications);
}
#[test]
fn deliberate_short_fling_commits_but_a_slow_short_drag_returns() {
    let shell = Shell::new();
    for (elapsed, expected) in [(40, Screen::Applications), (400, Screen::Home)] {
        let mut ui = UiState::new();
        ui.pointer(300, 600, Phase::Down, &shell, 0);
        ui.pointer(250, 600, Phase::Move, &shell, elapsed);
        ui.pointer(250, 600, Phase::Up, &shell, elapsed + 10);
        assert_eq!(ui.screen(), expected);
    }
}
#[test]
fn a_settling_page_can_be_grabbed_again_without_jump_or_ignored_input() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.pointer(400, 600, Phase::Down, &shell, 0);
    ui.pointer(200, 600, Phase::Move, &shell, 100);
    ui.pointer(200, 600, Phase::Up, &shell, 110);
    let offset = ui.page_offset(150);
    ui.pointer(100, 600, Phase::Down, &shell, 150);
    assert_eq!(ui.page_offset(150), offset);
    ui.pointer(300, 610, Phase::Move, &shell, 210);
    assert!(ui.page_offset(210) > offset);
    ui.pointer(300, 610, Phase::Up, &shell, 220);
    assert_eq!(ui.screen(), Screen::Home);
}

#[test]
fn coalesced_release_coordinates_are_used_even_without_an_intermediate_move() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.pointer(400, 600, Phase::Down, &shell, 0);
    assert_eq!(ui.pointer(160, 610, Phase::Up, &shell, 180), None);
    assert_eq!(ui.screen(), Screen::Applications);
    assert_eq!(ui.modal(), None);
}
