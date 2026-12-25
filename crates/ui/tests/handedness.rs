use gen_desktop::{Handedness, preferences::MAX_BYTES};
use gen_hal::SystemButton;
use gen_shell::Shell;
use gen_system::graphics::Mode;
use gen_ui::{Action, Modal, Phase, Rect, Screen, UiState, layout};

// These tests retain two complete sessions at once. Put fixtures on the heap
// outside any hot-path measurement instead of enlarging the test thread stack.
#[inline(never)]
fn session() -> (Box<Shell>, Box<UiState>) {
    let mut shell = Box::new(Shell::new());
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    (shell, ui)
}

fn tap(ui: &mut UiState, shell: &Shell, rect: Rect, now: u64) {
    let (x, y) = (rect.x + rect.w / 2, rect.y + rect.h / 2);
    assert_eq!(ui.pointer(x, y, Phase::Down, shell, now), None);
    assert_eq!(ui.pointer(x, y, Phase::Up, shell, now + 16), None);
}

#[test]
fn preferred_hand_is_accessible_in_every_graphics_profile_and_persisted() {
    for mode in Mode::ALL {
        let (shell, mut ui) = session();
        ui.activate(Action::GraphicsMode(mode), 1);
        ui.open(Modal::Preferences, 10);
        assert_eq!(ui.desktop().handedness(), Handedness::Right);
        let revision = ui.preferences_revision();
        tap(
            &mut ui,
            &shell,
            layout::appearance::handedness_choice(1),
            1000,
        );
        assert_eq!(ui.desktop().handedness(), Handedness::Left);
        assert_ne!(ui.preferences_revision(), revision);
        assert_eq!(ui.modal(), Some(Modal::Preferences));

        let mut bytes = [0; MAX_BYTES];
        let size = ui.encode_preferences(&mut bytes);
        assert!(size > 0 && size <= MAX_BYTES);
        let (_, mut restored) = session();
        restored.restore_preferences(&bytes[..size]).unwrap();
        assert_eq!(restored.desktop().handedness(), Handedness::Left);

        // The explicit preference controls stay put while the workspace is
        // mirrored; the release cannot land on a different setting.
        tap(
            &mut ui,
            &shell,
            layout::appearance::handedness_choice(0),
            2000,
        );
        assert_eq!(ui.desktop().handedness(), Handedness::Right);
        assert_eq!(ui.graphics_mode(), mode);
    }
}

#[test]
fn changing_hand_preserves_logical_workspace_and_mirrors_its_anchors_once() {
    let (_, mut ui) = session();
    ui.navigate(Screen::Applications, 1);
    let before = ui.launcher_layout(1000);
    ui.activate(Action::Handedness(Handedness::Left), 1100);
    assert_eq!(ui.screen(), Screen::Applications);
    let after = ui.launcher_layout(2000);
    for (right, left) in [
        (before.rail, after.rail),
        (before.content, after.content),
        (before.search, after.search),
        (before.communication, after.communication),
    ] {
        assert_eq!(left.x, gen_ui::WIDTH as i32 - right.x - right.w);
        assert_eq!((left.y, left.w, left.h), (right.y, right.w, right.h));
    }
    ui.activate(Action::Handedness(Handedness::Right), 2100);
    assert_eq!(ui.screen(), Screen::Applications);
    assert_eq!(ui.launcher_layout(3000), before);
}

#[test]
fn covered_session_cannot_change_preferred_hand() {
    let (_, mut ui) = session();
    ui.activate(Action::Handedness(Handedness::Left), 1);
    ui.system_button(SystemButton::Power, 10);
    let revision = ui.preferences_revision();
    ui.activate(Action::Handedness(Handedness::Right), 20);
    assert_eq!(ui.desktop().handedness(), Handedness::Left);
    assert_eq!(ui.preferences_revision(), revision);
}
