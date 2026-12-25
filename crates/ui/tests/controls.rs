use gen_desktop::catalog::Control;
use gen_shell::Shell;
use gen_ui::{Action, CACHE_PIXELS, Effect, Modal, PIXELS, Phase, Renderer, UiState, layout};

fn place_on_taller_grid(ui: &mut UiState, control: Control, slot: usize) {
    let mut bytes = [0; gen_desktop::preferences::MAX_BYTES];
    let size = ui.encode_preferences(&mut bytes);
    let (mut desktop, reduced, contrast) =
        gen_desktop::Desktop::decode_preferences(&bytes[..size]).unwrap();
    desktop.move_control(control, gen_desktop::controls::Destination::Grid(slot));
    let size = desktop.encode_preferences(&mut bytes, reduced, contrast);
    ui.restore_preferences(&bytes[..size]).unwrap();
}

#[test]
fn blank_middle_origins_dismiss_without_activating_controls_and_cancel_restores() {
    let shell = Shell::new();
    for hand in gen_desktop::Handedness::ALL {
        for cancel in [false, true] {
            let mut ui = UiState::new();
            ui.activate(Action::Handedness(hand), 0);
            ui.activate(Action::ReducedMotion, 0);
            ui.open(Modal::Controls, 1);
            let l = ui.controls_layout(10);
            // Between the icon and the next row, well inside the expanded grid.
            let x = l.grid_viewport.x + l.grid_viewport.w / 2;
            let y = l.grid_viewport.y + 75;
            assert!(l.grid_viewport.contains(x, y));
            assert!(l.close_origin(ui.desktop().controls(), x, y));
            let shortcuts = *ui.desktop().shortcuts();
            assert_eq!(ui.pointer(x, y, Phase::Down, &shell, 100), None);
            assert_eq!(ui.pointer(x, y - 80, Phase::Move, &shell, 150), None);
            assert_eq!(
                ui.pointer(
                    x,
                    y - 130,
                    if cancel { Phase::Cancel } else { Phase::Up },
                    &shell,
                    180
                ),
                None
            );
            assert_eq!(ui.modal(), cancel.then_some(Modal::Controls));
            assert_eq!(ui.controls_scroll_offset(), 0);
            assert_eq!(*ui.desktop().shortcuts(), shortcuts);
        }
    }
}

#[test]
fn header_taps_holds_and_small_jitter_never_open_the_control_center() {
    let shell = Shell::new();
    for screen in [
        gen_ui::Screen::Home,
        gen_ui::Screen::Widgets,
        gen_ui::Screen::Applications,
        gen_ui::Screen::Settings,
    ] {
        for (x, y) in [
            (30, 30),
            (65, 30),
            (120, 30),
            (205, 30),
            (244, 57),
            (478, 30),
        ] {
            for (dx, dy, duration) in [(0, 0, 30), (0, 0, 600), (2, 12, 50)] {
                let mut ui = UiState::new();
                ui.activate(Action::ReducedMotion, 0);
                ui.navigate(screen, 10);
                ui.pointer(x, y, Phase::Down, &shell, 500);
                let x = (x + dx).min(479);
                assert_eq!(ui.pointer(x, y + dy, Phase::Move, &shell, 520), None);
                assert_eq!(
                    ui.modal(),
                    None,
                    "tap jitter must not even begin revealing the shade"
                );
                assert_eq!(
                    ui.pointer(x, y + dy, Phase::Up, &shell, 500 + duration),
                    None
                );
                assert_eq!(ui.modal(), None, "header tap at ({x}, {y}) on {screen:?}");
                assert_eq!(ui.screen(), screen);
            }
        }
    }
}

#[test]
fn empty_header_slots_are_inert_and_only_downward_swipes_can_open_the_shade() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.activate(Action::ReducedMotion, 0);
    // A configured shortcut retains its normal tap action.
    ui.pointer(266, 30, Phase::Down, &shell, 10);
    assert_eq!(
        ui.pointer(266, 30, Phase::Up, &shell, 20),
        Some(Effect::Control(Control::Wifi))
    );
    assert_eq!(ui.modal(), None);
    ui.open(Modal::Controls, 30);
    ui.activate(Action::Unpin(Control::Wifi), 40);
    ui.close(50);
    ui.pointer(266, 30, Phase::Down, &shell, 60);
    assert_eq!(ui.pointer(266, 30, Phase::Up, &shell, 80), None);
    assert_eq!(
        ui.modal(),
        None,
        "an empty favorite slot is not an open button"
    );
    // One coalesced release with a large horizontal component is not a pull.
    ui.pointer(80, 20, Phase::Down, &shell, 100);
    ui.pointer(420, 100, Phase::Up, &shell, 180);
    assert_eq!(ui.modal(), None);
    // A downward pull works even if the adapter only reports down/up.
    ui.pointer(266, 30, Phase::Down, &shell, 200);
    assert_eq!(ui.pointer(268, 180, Phase::Up, &shell, 280), None);
    assert!(ui.controls_expanded(280));
}

fn assert_unique(ui: &UiState) {
    for control in Control::ALL {
        let header = ui
            .desktop()
            .shortcuts()
            .iter()
            .filter(|v| **v == Some(control))
            .count();
        let pool = (0..Control::ALL.len())
            .filter(|i| ui.desktop().pool(*i) == Some(control))
            .count();
        assert_eq!(
            header + pool,
            1,
            "{control:?} must occupy exactly one place"
        );
    }
}

#[test]
fn shade_follows_the_finger_and_settles_from_the_same_extent() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let favorites = *ui.desktop().shortcuts();
    ui.pointer(120, 30, Phase::Down, &shell, 0);
    for (time, y) in [(20, 60), (40, 130), (60, 260)] {
        ui.pointer(120, y, Phase::Move, &shell, time);
        assert_eq!(ui.controls_extent(time), y - 30);
        assert!(!ui.controls_expanded(time));
        assert_eq!(*ui.desktop().shortcuts(), favorites);
    }
    ui.pointer(120, 260, Phase::Up, &shell, 70);
    assert_eq!(ui.controls_extent(70), 230, "no jump on release");
    let mut previous = 230;
    for time in (70..=310).step_by(16) {
        let extent = ui.controls_extent(time);
        assert!(extent >= previous && extent <= 736);
        previous = extent;
    }
    assert!(ui.controls_expanded(310));
    ui.pointer(240, 784, Phase::Down, &shell, 400);
    ui.pointer(240, 650, Phase::Move, &shell, 440);
    assert_eq!(ui.controls_extent(440), 602);
    ui.pointer(240, 650, Phase::Up, &shell, 460);
    assert_eq!(ui.controls_extent(460), 602);
    assert_eq!(ui.controls_extent(700), 0);
}

#[test]
fn slow_short_or_cancelled_pulls_restore_the_original_endpoint() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.pointer(120, 30, Phase::Down, &shell, 0);
    ui.pointer(120, 70, Phase::Move, &shell, 80);
    ui.pointer(120, 70, Phase::Up, &shell, 90);
    assert_eq!(ui.controls_extent(330), 0);
    ui.open_search(300);
    ui.open(Modal::Controls, 400);
    ui.pointer(240, 740, Phase::Down, &shell, 700);
    ui.pointer(240, 400, Phase::Move, &shell, 730);
    ui.pointer(0, 0, Phase::Cancel, &shell, 750);
    assert!(
        ui.controls_expanded(990),
        "lost input while collapsing restores the open panel"
    );
    assert_unique(&ui);
}

#[test]
fn header_hold_only_removes_when_the_panel_is_fully_expanded() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let before = *ui.desktop().shortcuts();
    ui.pointer(266, 30, Phase::Down, &shell, 0);
    assert_eq!(ui.pointer(266, 30, Phase::Up, &shell, 500), None);
    assert_eq!(ui.modal(), None);
    assert_eq!(*ui.desktop().shortcuts(), before);
    ui.activate(Action::Unpin(Control::Wifi), 600);
    assert_eq!(*ui.desktop().shortcuts(), before);
    ui.open(Modal::Controls, 1000);
    ui.pointer(266, 30, Phase::Down, &shell, 1100);
    assert_eq!(ui.pointer(266, 30, Phase::Up, &shell, 1600), None);
    assert_eq!(
        *ui.desktop().shortcuts(),
        before,
        "press during opening is ignored"
    );
    // Releasing the captured animation at 1600 resumes its remaining motion.
    let r = layout::shortcut(&ui, 0, 1900);
    ui.pointer(r.x + 34, r.y + 34, Phase::Down, &shell, 1900);
    assert_eq!(
        ui.pointer(r.x + 34, r.y + 34, Phase::Up, &shell, 2400),
        None
    );
    assert_eq!(ui.desktop().shortcuts()[0], None);
    assert_eq!(
        ui.desktop().controls().pool_index(Control::Wifi),
        Some(Control::ALL.len() - gen_desktop::SHORTCUT_CAPACITY)
    );
    assert_unique(&ui);
}

#[test]
fn dropping_outside_favorites_cancels_and_an_occupied_slot_returns_its_old_control() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.open(Modal::Controls, 0);
    let before = *ui.desktop().shortcuts();
    let slot = ui.controls_layout(300).favorite_slot(4);
    let target = (slot.x + slot.w / 2, slot.y + slot.h / 2);
    for (time, target) in [(300, (220, 680)), (1000, (100, 30)), (1700, target)] {
        // The grid now moves while entering: sample the same presentation time
        // as the pointer instead of its unrendered initial frame at t=0.
        let r = ui.control_rect(Control::Bluetooth, time);
        ui.pointer(r.x + 34, r.y + 34, Phase::Down, &shell, time);
        ui.pointer(r.x + 34, r.y + 34, Phase::Move, &shell, time + 460);
        ui.pointer(target.0, target.1, Phase::Move, &shell, time + 500);
        assert_eq!(
            *ui.desktop().shortcuts(),
            before,
            "model changes only on a valid drop"
        );
        assert_unique(&ui);
        assert_eq!(
            ui.pointer(target.0, target.1, Phase::Up, &shell, time + 510),
            None
        );
        assert_unique(&ui);
    }
    assert_eq!(ui.desktop().shortcuts()[4], Some(Control::Bluetooth));
    assert!((0..Control::ALL.len()).any(|i| ui.desktop().pool(i) == Some(Control::Settings)));
    assert!((0..Control::ALL.len()).all(|i| ui.desktop().pool(i) != Some(Control::Bluetooth)));
}

#[test]
fn shortcut_notice_does_not_cover_the_morphed_controls_or_intercept_the_next_tap() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.open(Modal::Controls, 0);
    let r = layout::shortcut(&ui, 4, 400);
    ui.pointer(r.x + 34, r.y + 34, Phase::Down, &shell, 400);
    ui.pointer(r.x + 34, r.y + 34, Phase::Up, &shell, 1000);
    let notice = layout::notice(&ui, 1001).expect("unpin feedback");
    let l = ui.controls_layout(1001);
    for control in gen_desktop::catalog::Control::ALL {
        let r = l.control(ui.desktop().controls(), control);
        let r = if ui.desktop().shortcuts().contains(&Some(control)) {
            r
        } else {
            r.intersection(l.grid_viewport)
        };
        assert!(notice.y >= r.y + r.h || notice.y + notice.h <= r.y);
    }
    let r = layout::shortcut(&ui, 3, 1001);
    ui.pointer(r.x + 34, r.y + 34, Phase::Down, &shell, 1001);
    assert_eq!(
        ui.pointer(r.x + 34, r.y + 34, Phase::Up, &shell, 1020),
        Some(Effect::Control(Control::Location))
    );
}

#[test]
fn dragging_brightness_does_not_collapse_the_panel_and_short_taps_still_activate() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.open(Modal::Controls, 0);
    let l = ui.controls_layout(300);
    let y = l.brightness.y + l.brightness.h / 2;
    ui.pointer(l.brightness_x(40), y, Phase::Down, &shell, 300);
    ui.pointer(l.brightness_x(100), y - 6, Phase::Move, &shell, 350);
    ui.pointer(l.brightness_x(100), y - 6, Phase::Up, &shell, 400);
    assert!(ui.controls_expanded(400));
    assert!(ui.desktop().brightness() > 90);
    let r = layout::shortcut(&ui, 0, 500);
    ui.pointer(r.x + 34, r.y + 34, Phase::Down, &shell, 500);
    assert_eq!(
        ui.pointer(r.x + 34, r.y + 34, Phase::Up, &shell, 501),
        Some(Effect::Control(Control::Wifi))
    );
}

#[test]
fn control_pull_pushes_launcher_and_keeps_one_cached_blur() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 0);
    let home = pixels.clone();
    let origin = ui.launcher_layout(0);
    ui.open(Modal::Controls, 100);
    renderer.render(&mut pixels, &mut ui, &shell, 100);
    assert!(pixels == home);
    let blurs = renderer.stats().backdrop_blurs;
    for now in [120, 140, 180, 220] {
        renderer.render(&mut pixels, &mut ui, &shell, now);
        let l = ui.launcher_layout(now);
        let hero = ui.controls_layout(now);
        assert!((hero.header.clock.y..=104).contains(&hero.clock.y));
        assert_eq!(
            l.communication.y,
            origin.communication.y + ui.controls_extent(now)
        );
        assert_eq!(renderer.stats().backdrop_blurs, blurs);
    }
    ui.close(400);
    renderer.render(&mut pixels, &mut ui, &shell, 700);
    assert_eq!(ui.modal(), None);
    assert_eq!(ui.launcher_layout(700), origin);
    assert!(pixels == home, "closing restores the exact scene");
}

#[test]
fn vacant_first_or_middle_favorite_keeps_every_control_hit_identical_to_drawing() {
    let shell = Shell::new();
    for removed in [Control::Wifi, Control::Microphone] {
        let mut ui = UiState::new();
        ui.activate(Action::ReducedMotion, 0);
        ui.open(Modal::Controls, 10);
        ui.activate(Action::Unpin(removed), 20);
        let l = ui.controls_layout(30);
        for control in Control::ALL {
            let r = l.control(ui.desktop().controls(), control);
            assert_eq!(
                layout::hit_at(&ui, &shell, r.x + r.w / 2, r.y + r.h / 2, 30),
                Some(Action::Control(control)),
                "empty favorite must not intercept {control:?}"
            );
        }
        assert_unique(&ui);
    }
}

#[test]
fn settling_controls_can_be_recaptured_in_both_directions_and_cancel_without_jumping() {
    let shell = Shell::new();
    for closing in [false, true] {
        let mut ui = UiState::new();
        ui.open(Modal::Controls, 0);
        let start = if closing {
            ui.close(300);
            380
        } else {
            80
        };
        let visible = ui.controls_extent(start);
        ui.pointer(240, 400, Phase::Down, &shell, start);
        assert_eq!(ui.controls_extent(start), visible);
        let dy = if closing { 40 } else { -40 };
        ui.pointer(240, 400 + dy, Phase::Move, &shell, start + 40);
        assert_eq!(ui.controls_extent(start + 40), visible + dy);
        ui.pointer(240, 400 + dy, Phase::Cancel, &shell, start + 50);
        assert_eq!(ui.controls_extent(start + 50), visible + dy);
        assert_eq!(
            ui.controls_extent(start + 400),
            if closing { 0 } else { 736 }
        );
    }
}

#[test]
fn controls_preserve_the_captured_communication_and_search_geometry() {
    let mut ui = UiState::new();
    ui.activate(Action::ReducedMotion, 0);
    ui.activate(
        Action::Communication(gen_app_contract::communication::Tab::Messages),
        10,
    );
    for (iteration, searching) in [false, true].into_iter().enumerate() {
        let at = iteration as u64 * 1000;
        if searching {
            ui.open_search(at + 100);
        }
        let before = ui.launcher_layout(at + 200);
        ui.open(Modal::Controls, at + 300);
        assert_eq!(ui.controls_source_layout(), before);
        ui.close(at + 400);
        assert_eq!(ui.modal(), Some(Modal::Communication));
        assert_eq!(ui.launcher_layout(at + 500), before);
        assert_eq!(ui.search_visible(), searching);
    }
}

#[test]
fn dragged_control_has_one_visible_icon_and_hold_removal_happens_before_release() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut cache = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    ui.open(Modal::Controls, 0);
    renderer.render(&mut pixels, &mut ui, &shell, 300);
    let lit = |pixels: &[u32], cx: usize, cy: usize| {
        (cy - 12..cy + 12)
            .flat_map(|y| (cx - 12..cx + 12).map(move |x| pixels[y * 480 + x]))
            .filter(|p| ((*p >> 16) & 255) + ((*p >> 8) & 255) + (*p & 255) > 480)
            .count()
    };
    let r = layout::control_pool(&ui, 0);
    let (sx, sy) = (r.x + 34, r.y + 34);
    assert!(lit(&pixels, sx as usize, sy as usize) > 0);
    ui.pointer(sx, sy, Phase::Down, &shell, 400);
    renderer.render(&mut pixels, &mut ui, &shell, 860);
    ui.pointer(240, 600, Phase::Move, &shell, 900);
    renderer.render(&mut pixels, &mut ui, &shell, 900);
    assert_eq!(
        lit(&pixels, sx as usize, sy as usize),
        0,
        "the source cell reserves space without duplicating the icon"
    );
    assert!(lit(&pixels, 240, 600) > 0);
    let target = ui.controls_layout(920).favorite_slot(4);
    let (x, y) = (target.x + target.w / 2, target.y + target.h / 2);
    ui.pointer(x, y, Phase::Move, &shell, 920);
    ui.pointer(x, y, Phase::Up, &shell, 930);
    let r = layout::shortcut(&ui, 4, 1000);
    ui.pointer(r.x + 34, r.y + 34, Phase::Down, &shell, 1000);
    renderer.render(&mut pixels, &mut ui, &shell, 1460);
    assert_eq!(
        ui.desktop().shortcuts()[4],
        None,
        "a stationary hold removes before release"
    );
    assert_eq!(
        ui.pointer(r.x + 34, r.y + 34, Phase::Up, &shell, 1500),
        None
    );
    assert_unique(&ui);
}

#[test]
fn reduced_motion_keeps_direct_manipulation_and_snaps_only_on_release() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.activate(Action::ReducedMotion, 0);
    ui.pointer(120, 30, Phase::Down, &shell, 10);
    ui.pointer(120, 150, Phase::Move, &shell, 30);
    assert_eq!(ui.controls_extent(30), 120);
    ui.pointer(120, 150, Phase::Up, &shell, 40);
    assert!(ui.controls_expanded(40));
    assert!(!ui.animating(40));
    ui.close(50);
    assert_eq!(ui.modal(), None);
}

#[test]
fn short_deliberate_flicks_open_and_close_without_a_release_jump() {
    let shell = Shell::new();
    for split in [false, true] {
        let mut ui = UiState::new();
        ui.pointer(120, 30, Phase::Down, &shell, 0);
        if split {
            ui.pointer(120, 50, Phase::Move, &shell, 20);
        }
        ui.pointer(120, 70, Phase::Up, &shell, 40);
        assert_eq!(ui.controls_extent(40), 40);
        assert!(ui.controls_expanded(300));
        ui.pointer(240, 784, Phase::Down, &shell, 400);
        if split {
            ui.pointer(240, 764, Phase::Move, &shell, 420);
        }
        ui.pointer(240, 744, Phase::Up, &shell, 440);
        assert_eq!(ui.controls_extent(440), 696);
        assert_eq!(ui.controls_extent(700), 0);
    }
}

#[test]
fn every_favorite_occupancy_uses_the_same_mirrored_drawing_and_touch_projection() {
    use gen_desktop::Handedness;
    let shell = Shell::new();
    for hand in Handedness::ALL {
        for mask in 0..32 {
            let mut ui = UiState::new();
            ui.activate(Action::Handedness(hand), 0);
            ui.activate(Action::ReducedMotion, 1);
            ui.open(Modal::Controls, 2);
            let favorites = *ui.desktop().shortcuts();
            for (index, control) in favorites.into_iter().enumerate() {
                if mask & (1 << index) == 0 {
                    ui.activate(Action::Unpin(control.unwrap()), 3);
                }
            }
            assert_unique(&ui);
            let l = ui.controls_layout(10);
            assert_eq!(l.columns, 5);
            for control in Control::ALL {
                let r = l.control(ui.desktop().controls(), control);
                let hit = layout::hit_at(&ui, &shell, r.x + r.w / 2, r.y + r.h / 2, 10);
                if ui.desktop().shortcuts().contains(&Some(control))
                    || r.intersection(l.grid_viewport) == r
                {
                    assert_eq!(hit, Some(Action::Control(control)), "{hand:?}, mask={mask}");
                } else {
                    assert_ne!(
                        hit,
                        Some(Action::Control(control)),
                        "clipped controls cannot activate"
                    );
                }
            }
        }
    }
}

#[test]
fn empty_favorites_keep_full_targets_and_pool_scroll_does_not_move_hero_or_tools() {
    use gen_desktop::Handedness;
    let shell = Shell::new();
    for hand in Handedness::ALL {
        let mut ui = UiState::new();
        ui.activate(Action::Handedness(hand), 0);
        ui.activate(Action::ReducedMotion, 1);
        ui.open(Modal::Controls, 2);
        for control in Control::ALL {
            ui.activate(Action::Unpin(control), 3);
        }
        let mut saved = [0; gen_desktop::preferences::MAX_BYTES];
        let size = ui.encode_preferences(&mut saved);
        let mut desktop = gen_desktop::Desktop::decode_preferences(&saved[..size])
            .unwrap()
            .0;
        // A free position persisted on a taller device stays reachable by scroll.
        let columns = ui.controls_layout(10).columns;
        let rows = ui.controls_layout(10).visible_slots().end.div_ceil(columns);
        desktop.move_control(
            Control::Activity,
            gen_desktop::controls::Destination::Grid(rows * columns),
        );
        let mut bytes = [0; gen_desktop::preferences::MAX_BYTES];
        let n = desktop.encode_preferences(&mut bytes, true, false);
        ui.restore_preferences(&bytes[..n]).unwrap();
        let before = ui.controls_layout(10);
        assert!(ui.controls_scroll_max() > 0);
        let last = before.control(ui.desktop().controls(), Control::Activity);
        assert_eq!(last.w, 60);
        assert_eq!(last.h, 60);
        assert_ne!(
            layout::hit_at(&ui, &shell, last.x + 30, last.y + 30, 10),
            Some(Action::Control(Control::Activity))
        );
        let origin = before.control(ui.desktop().controls(), Control::Usb);
        let (x, y) = (origin.x + origin.w / 2, origin.y + origin.h / 2);
        assert_eq!(ui.pointer(x, y, Phase::Down, &shell, 100), None);
        assert_eq!(ui.pointer(x, y - 110, Phase::Move, &shell, 150), None);
        assert_eq!(ui.pointer(x, y - 110, Phase::Up, &shell, 180), None);
        assert_eq!(ui.controls_scroll_offset(), ui.controls_scroll_max());
        assert!(ui.controls_expanded(180));
        let after = ui.controls_layout(180);
        for (a, b) in [
            (before.logo, after.logo),
            (before.clock, after.clock),
            (before.date, after.date),
            (before.battery, after.battery),
            (before.favorites, after.favorites),
            (before.brightness, after.brightness),
            (before.privacy, after.privacy),
        ] {
            assert_eq!(a, b);
        }
        let last = after.control(ui.desktop().controls(), Control::Activity);
        assert_eq!(last.intersection(after.grid_viewport), last);
        assert_eq!(
            layout::hit_at(&ui, &shell, last.x + 30, last.y + 30, 190),
            Some(Action::Control(Control::Activity))
        );
        // A hold picks up the newly visible item and drops into the logical
        // fifth slot in either hand; the remaining pool keeps one identity.
        let slot = after.favorite_slot(4);
        let (tx, ty) = (slot.x + slot.w / 2, slot.y + slot.h / 2);
        ui.pointer(last.x + 30, last.y + 30, Phase::Down, &shell, 300);
        ui.pointer(last.x + 30, last.y + 30, Phase::Move, &shell, 760);
        ui.pointer(tx, ty, Phase::Move, &shell, 780);
        assert_eq!(ui.pointer(tx, ty, Phase::Up, &shell, 800), None);
        assert_eq!(ui.desktop().shortcuts()[4], Some(Control::Activity));
        assert_unique(&ui);
        ui.pointer(240, 110, Phase::Down, &shell, 1000);
        ui.pointer(240, 30, Phase::Up, &shell, 1080);
        assert_eq!(ui.modal(), None, "the hero remains a close gesture origin");
    }
}

#[test]
fn controls_restore_the_exact_interrupted_search_pose_before_resuming() {
    use gen_app_contract::communication::Tab;
    for screen in [
        gen_ui::Screen::Home,
        gen_ui::Screen::Applications,
        gen_ui::Screen::Widgets,
    ] {
        for communication in [false, true] {
            let mut ui = UiState::new();
            ui.navigate(screen, 0);
            if communication {
                ui.activate(Action::Communication(Tab::Messages), 500);
            }
            ui.open_search(1000);
            let at = 1080;
            let before = ui.launcher_layout(at);
            let search = ui.search_layout(at);
            assert!(before.search_progress > 0 && before.search_progress < 1024);
            ui.open(Modal::Controls, at);
            assert_eq!(ui.controls_source_layout(), before);
            ui.close(1500);
            ui.key(gen_hal::KeyCode::Up, 1740);
            assert_eq!(ui.launcher_layout(1740), before);
            assert_eq!(ui.search_layout(1740).field, search.field);
            assert_eq!(ui.search_progress(2100), 1024);
        }
    }
}

#[test]
fn controls_scroll_retains_sampled_inertia_and_stopping_it_cannot_activate_a_control() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.open(Modal::Controls, 0);
    for control in Control::ALL {
        ui.activate(Action::Unpin(control), 300);
    }
    place_on_taller_grid(&mut ui, Control::Activity, 40);
    let before = *ui.desktop().shortcuts();
    let r = ui.control_rect(Control::Usb, 400);
    let (x, y) = (r.x + 30, r.y + 30);
    ui.pointer_sample(x, y, Phase::Down, &shell, 400, 400);
    ui.pointer_sample(x, y - 30, Phase::Move, &shell, 420, 1000);
    ui.pointer_sample(x, y - 30, Phase::Up, &shell, 440, 1000);
    assert_eq!(ui.controls_scroll_offset(), 30);
    assert!(ui.animating(1000));
    let r = ui
        .controls_layout(1020)
        .control(ui.desktop().controls(), Control::Privacy);
    let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
    assert_eq!(ui.pointer(x, y, Phase::Down, &shell, 1020), None);
    assert!(ui.controls_scroll_offset() > 30);
    assert!(!ui.animating(1020));
    assert_eq!(ui.pointer(x, y, Phase::Up, &shell, 1040), None);
    assert_eq!(*ui.desktop().shortcuts(), before);
    assert!(ui.controls_expanded(1040));
}

#[test]
fn pinning_the_last_distant_cell_clamps_scroll_without_compacting_other_positions() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.activate(Action::ReducedMotion, 0);
    ui.open(Modal::Controls, 1);
    for control in Control::ALL {
        ui.activate(Action::Unpin(control), 2);
    }
    place_on_taller_grid(&mut ui, Control::Wifi, 20);
    let r = ui
        .controls_layout(100)
        .control(ui.desktop().controls(), Control::Usb);
    let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
    ui.pointer(x, y, Phase::Down, &shell, 100);
    ui.pointer(x, y - 130, Phase::Up, &shell, 150);
    assert!(ui.controls_scroll_offset() > 0);
    ui.activate(Action::Pin(Control::Wifi, 0), 200);
    ui.activate(Action::Pin(Control::Bluetooth, 1), 210);
    assert_eq!(ui.controls_scroll_max(), 0);
    assert_eq!(ui.controls_scroll_offset(), 0);
    let l = ui.controls_layout(211);
    assert_eq!(
        l.control(ui.desktop().controls(), Control::Location).y,
        l.pool(
            ui.desktop()
                .controls()
                .pool_index(Control::Location)
                .unwrap()
        )
        .y
    );
    for control in Control::ALL {
        let r = l.control(ui.desktop().controls(), control);
        assert_eq!(
            layout::hit_at(&ui, &shell, r.x + r.w / 2, r.y + r.h / 2, 211),
            Some(Action::Control(control))
        );
    }
}
