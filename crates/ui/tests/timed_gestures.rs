use gen_shell::Shell;
use gen_ui::{Effect, Modal, Phase, Screen, UiState};

#[test]
fn queued_short_swipes_keep_their_velocity_but_start_animation_at_dispatch() {
    let shell = Shell::new();
    for delayed in [false, true] {
        let mut ui = UiState::new();
        for (x, time, phase) in [
            (240, 100, Phase::Down),
            (220, 120, Phase::Move),
            (200, 140, Phase::Up),
        ] {
            ui.pointer_sample(
                x,
                400,
                phase,
                &shell,
                time,
                if delayed { 1000 } else { time },
            );
        }
        assert_eq!(ui.screen(), Screen::Applications);
        let release = if delayed { 1000 } else { 140 };
        assert!(ui.page_offset(release).abs() > 0);
        assert_eq!(ui.page_offset(release + 500), 0);
        let mut ui = UiState::new();
        for (y, time, phase) in [
            (30, 100, Phase::Down),
            (50, 120, Phase::Move),
            (70, 140, Phase::Up),
        ] {
            ui.pointer_sample(
                120,
                y,
                phase,
                &shell,
                time,
                if delayed { 1000 } else { time },
            );
        }
        assert_eq!(ui.controls_extent(release), 40);
        assert!(ui.controls_expanded(release + 500));
    }
}

#[test]
fn equal_collection_times_do_not_forge_a_flick_and_security_uses_dispatch() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.pointer_sample(120, 30, Phase::Down, &shell, 10, 1000);
    ui.pointer_sample(120, 70, Phase::Up, &shell, 10, 1000);
    assert_eq!(ui.controls_extent(1500), 0);
    ui.set_secure_storage(true);
    ui.session_opened(2000);
    ui.pointer_sample(120, 400, Phase::Down, &shell, 10, 100000);
    ui.pointer_sample(120, 400, Phase::Up, &shell, 20, 100000);
    assert_eq!(ui.poll_device(120001), None);
    assert_eq!(ui.poll_device(220001), Some(Effect::Lock(true)));
}

#[test]
fn coalesced_list_release_preserves_inertia_without_spending_it_in_the_queue() {
    let mut reference = None;
    for delay in [0, 400] {
        let mut scroll = gen_ui::Scroll::new();
        scroll.begin(500, 100);
        scroll.track(460, 140, 1000);
        scroll.release_at_sampled(420, 180, 180 + delay, false, false, 1000);
        assert_eq!(scroll.offset(), 80, "the final coordinate is incorporated");
        scroll.advance(180 + delay, 1000);
        assert_eq!(scroll.offset(), 80, "inertia starts at distribution");
        scroll.advance(380 + delay, 1000);
        assert!(scroll.offset() > 80);
        if let Some(offset) = reference {
            assert_eq!(scroll.offset(), offset);
        }
        reference = Some(scroll.offset());
    }
}

#[test]
fn delayed_controls_recapture_freezes_the_visible_extent_at_dispatch() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.open(gen_ui::Modal::Controls, 0);
    ui.close(300);
    let visible = ui.controls_extent(380);
    ui.pointer_sample(240, 400, Phase::Down, &shell, 100, 380);
    ui.pointer_sample(240, 440, Phase::Up, &shell, 140, 400);
    assert_eq!(ui.controls_extent(400), visible + 40);
    assert!(ui.controls_expanded(700));
}

#[test]
fn delayed_first_motion_cancels_a_hold_before_opening_an_application_menu() {
    let shell = Shell::new();
    for phase in [Phase::Move, Phase::Up] {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.navigate(Screen::Applications, 0);
        let icon = ui.launcher_layout(500).app(0, 0);
        let (x, y) = (icon.x + icon.w / 2, icon.y + icon.h / 2);
        ui.pointer_sample(x, y, Phase::Down, &shell, 500, 500);
        assert_eq!(ui.pointer_sample(x + 80, y, phase, &shell, 550, 1000), None);
        assert_eq!(ui.modal(), None, "the movement is not a stationary hold");
        if phase == Phase::Move {
            assert_eq!(ui.page_offset(1000), 160);
            assert_eq!(
                ui.pointer_sample(x + 80, y, Phase::Up, &shell, 570, 1020),
                None
            );
        }
        assert_eq!(ui.screen(), Screen::Home, "sampled flick remains effective");
        assert_eq!(
            ui.open_task_count(),
            0,
            "release cannot launch the old target"
        );
    }
}

#[test]
fn stationary_reports_enter_editing_and_short_taps_still_launch() {
    let shell = Shell::new();
    for (phase, elapsed) in [(Phase::Move, 460), (Phase::Up, 460), (Phase::Up, 20)] {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        ui.navigate(Screen::Applications, 0);
        let icon = ui.launcher_layout(500).app(3, 0);
        let (x, y) = (icon.x + icon.w / 2, icon.y + icon.h / 2);
        ui.pointer(x, y, Phase::Down, &shell, 500);
        let effect = ui.pointer(x, y, phase, &shell, 500 + elapsed);
        if elapsed >= 450 {
            assert!(ui.editing());
            assert_eq!(ui.modal(), None);
            assert_eq!(effect, None);
            assert_eq!(ui.open_task_count(), 0);
        } else {
            assert!(matches!(ui.modal(), Some(Modal::Application(_))));
            assert!(matches!(effect, Some(Effect::Task(_))));
            assert_eq!(ui.open_task_count(), 1);
        }
    }
}

#[test]
fn delayed_first_motion_cannot_unpin_or_pick_up_a_control() {
    use gen_desktop::catalog::Control;
    let shell = Shell::new();
    for control in [Control::Wifi, Control::Bluetooth] {
        let mut ui = UiState::new();
        ui.open(Modal::Controls, 0);
        let before = *ui.desktop().shortcuts();
        let icon = ui
            .controls_layout(500)
            .control(ui.desktop().controls(), control);
        let (x, y) = (icon.x + icon.w / 2, icon.y + icon.h / 2);
        ui.pointer_sample(x, y, Phase::Down, &shell, 500, 500);
        ui.pointer_sample(x + 80, y, Phase::Move, &shell, 550, 1000);
        assert_eq!(*ui.desktop().shortcuts(), before);
        let target = ui.controls_layout(1020).favorite_slot(4);
        assert_eq!(
            ui.pointer_sample(
                target.x + target.w / 2,
                target.y + target.h / 2,
                Phase::Up,
                &shell,
                570,
                1020,
            ),
            None
        );
        assert_eq!(
            *ui.desktop().shortcuts(),
            before,
            "the displaced press never became a control drag"
        );
    }
}
