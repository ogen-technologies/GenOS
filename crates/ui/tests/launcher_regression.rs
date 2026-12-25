//! Pointer-level regression cases for the direct contextual launcher.
use gen_shell::Shell;
use gen_ui::{Action, Modal, Phase, Screen, UiState, layout};
fn tap(ui: &mut UiState, shell: &Shell, now: u64) {
    let r = ui.launcher_layout(now).search;
    ui.pointer(r.x + r.w / 2, r.y + r.h / 2, Phase::Down, shell, now);
    ui.pointer(
        r.x + r.w / 2 + 3,
        r.y + r.h / 2 + 2,
        Phase::Up,
        shell,
        now + 20,
    );
}
#[test]
fn one_tap_opens_local_search_in_each_settled_space() {
    let shell = Shell::new();
    for screen in [Screen::Home, Screen::Applications, Screen::Widgets] {
        let mut ui = UiState::new();
        ui.navigate(screen, 0);
        tap(&mut ui, &shell, 500);
        assert!(ui.search_active());
        assert!(ui.keyboard().visible());
        assert_eq!(ui.screen(), screen);
        assert_eq!(ui.modal(), None);
    }
}
#[test]
fn stationary_search_accepts_input_during_return_from_settings() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.navigate(Screen::Settings, 0);
    ui.navigate(Screen::Home, 300);
    tap(&mut ui, &shell, 320);
    assert!(ui.search_active());
}
#[test]
fn capture_preserves_edge_taps_with_small_drift_but_never_outside_starts() {
    let shell = Shell::new();
    for edge in 0..5 {
        let mut ui = UiState::new();
        let r = ui.launcher_layout(1000).search;
        let (sx, sy, dx, dy) = match edge {
            0 => (0, r.h / 2, -10, 0),
            1 => (r.w - 1, r.h / 2, 10, 0),
            2 => (r.w / 2, 0, 0, -10),
            3 => (r.w / 2, r.h - 1, 0, 10),
            _ => (r.w / 2, r.h / 2, 20, 0),
        };
        let (x, y) = (r.x + sx, r.y + sy);
        assert_eq!(
            layout::hit_at(&ui, &shell, x, y, 1000),
            Some(Action::Search)
        );
        ui.pointer(x, y, Phase::Down, &shell, 1000);
        ui.pointer(x + dx, y + dy, Phase::Up, &shell, 1020);
        assert!(ui.search_active(), "missed retained tap {sx}/{sy}");
    }
    let mut ui = UiState::new();
    let r = ui.launcher_layout(1000).search;
    ui.pointer(r.x - 20, r.y + 20, Phase::Down, &shell, 1000);
    ui.pointer(r.x + 20, r.y + 20, Phase::Up, &shell, 1020);
    assert!(!ui.search_active());
}
#[test]
fn cancel_and_horizontal_swipe_do_not_activate_the_search_capsule() {
    let shell = Shell::new();
    for phase in [Phase::Cancel, Phase::Move] {
        let mut ui = UiState::new();
        let r = ui.launcher_layout(1000).search;
        let x = r.x + r.w / 2;
        assert_eq!(
            layout::hit_at(&ui, &shell, x, r.y + 20, 1000),
            Some(Action::Search)
        );
        ui.pointer(x, r.y + 20, Phase::Down, &shell, 1000);
        ui.pointer(r.x - 40, r.y + 20, phase, &shell, 1100);
        ui.pointer(r.x - 40, r.y + 20, Phase::Up, &shell, 1200);
        assert!(!ui.search_active());
        assert!(!ui.keyboard().focused());
    }
}
#[test]
fn search_reopens_after_close_without_waiting_for_a_presented_frame() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.open_search(1000);
    ui.close(1500);
    tap(&mut ui, &shell, 1800);
    assert!(ui.search_active());
}
#[test]
fn captured_search_cannot_survive_navigation_or_lock() {
    let shell = Shell::new();
    for lock in [false, true] {
        let mut ui = UiState::new();
        let r = ui.launcher_layout(1000).search;
        ui.pointer(r.x + 30, r.y + 30, Phase::Down, &shell, 1000);
        if lock {
            ui.clear_private_view(1010);
            ui.open(Modal::Unlock, 1010);
        } else {
            ui.navigate(Screen::Applications, 1010);
        }
        ui.pointer(r.x + 30, r.y + 30, Phase::Up, &shell, 1030);
        assert!(!ui.search_active());
    }
}
#[test]
fn asynchronous_catalog_refresh_preserves_a_captured_search_tap() {
    use gen_app_contract::*;
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    let r = ui.launcher_layout(1000).search;
    ui.pointer(r.x + 30, r.y + 30, Phase::Down, &shell, 1000);
    shell
        .trusted_applications_mut()
        .activate_verified(
            AppId([42; 32]),
            [4; 32],
            AppManifest {
                target: None,
                bundle: Text::literal("org.test.search"),
                name: Text::literal("Search test"),
                description: Text::EMPTY,
                version: 1,
                abi: 4,
                data_schema: 1,
                icon_color: 0x88ccbb,
                permissions: Permissions::NONE,
                fields: [None; FIELD_CAPACITY],
                integration: None,
            },
            [8; 32],
            1,
        )
        .unwrap();
    ui.sync_applications(&shell);
    ui.pointer(r.x + 30, r.y + 30, Phase::Up, &shell, 1040);
    assert!(ui.search_active());
}
