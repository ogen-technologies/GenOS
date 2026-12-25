//! Circular shelves share bounded inertia and always settle on complete cells.
#[path = "support/library.rs"]
mod support;
use gen_desktop::{Handedness, orbit::CategoryId};
use gen_shell::Shell;
use gen_system::graphics::Mode;
use gen_ui::{Action, Phase, Screen, UiState, library_layout};
use support::*;

fn animated(hand: Handedness) -> (Box<Shell>, Box<UiState>, CategoryId) {
    let (shell, mut ui, cat) = fixture();
    ui.activate(Action::ReducedMotion, 400);
    ui.activate(Action::Handedness(hand), 410);
    frame(&mut ui, &shell, 700);
    (shell, ui, cat)
}
fn row(
    ui: &UiState,
    cat: CategoryId,
    now: u64,
) -> impl Iterator<Item = library_layout::LibraryPlacement> + '_ {
    (0..ui.library_item_count())
        .filter_map(move |i| ui.library_placement(i, now))
        .filter(move |p| p.category == Some(cat) && p.icon.h != 36)
}
// Recover the public circular position from the zero-th projected column and
// its stable identity. This also exercises the actual mirrored layout.
fn offset(ui: &UiState, cat: CategoryId, now: u64) -> i32 {
    let p = row(ui, cat, now).nth(1).unwrap();
    let l = ui.launcher_layout(now);
    let index = library_layout::section_items(ui.desktop().orbit(), Some(cat))
        .position(|(_, item)| item == p.item)
        .unwrap() as i32;
    let x = l
        .handedness
        .x(p.icon.x - l.content.x, p.icon.w, l.content.w)
        + l.content.x;
    index * (l.content.w / 5) + l.content.x + (l.content.w / 5 - 52) / 2 - x
}
fn aligned(ui: &UiState, cat: CategoryId, position: i32, now: u64) -> i32 {
    let step = ui.launcher_layout(now).content.w / 5;
    let cycle =
        step * library_layout::section_items(ui.desktop().orbit(), Some(cat)).count() as i32;
    ((position + step / 2).div_euclid(step) * step).rem_euclid(cycle)
}
fn assert_complete_cells(ui: &UiState, cat: CategoryId, now: u64) {
    let l = ui.launcher_layout(now);
    assert_eq!(offset(ui, cat, now).rem_euclid(l.content.w / 5), 0);
    let vp = l.apps_viewport();
    let mut visible = 0;
    for p in row(ui, cat, now) {
        let intersection = p.icon.intersection(vp);
        if intersection.w > 0 && intersection.h > 0 {
            assert_eq!(
                intersection, p.icon,
                "no partial icon at rest: {:?}",
                p.icon
            );
            visible += 1;
        }
    }
    assert_eq!(visible, 5);
}
fn swipe(ui: &mut UiState, shell: &Shell, cat: CategoryId, at: u64, end: Phase) {
    let y = row(ui, cat, at).next().unwrap().icon.y + 26;
    ui.pointer(350, y, Phase::Down, shell, at);
    ui.pointer(280, y, Phase::Move, shell, at + 40);
    ui.pointer(250, y, end, shell, at + 60);
    frame(ui, shell, at + 60);
}

#[test]
fn release_decelerates_in_both_hands_with_bounded_travel_and_no_library_mutation() {
    for hand in Handedness::ALL {
        let (shell, mut ui, cat) = animated(hand);
        let before = ui.desktop().orbit().clone();
        swipe(&mut ui, &shell, cat, 1000, Phase::Up);
        let origin = offset(&ui, cat, 1060);
        let step = ui.launcher_layout(1060).content.w / 5;
        let cycle =
            step * library_layout::section_items(ui.desktop().orbit(), Some(cat)).count() as i32;
        let mut previous = 0;
        for elapsed in [0, 20, 40, 80, 120, 200, 280, 400] {
            let now = 1060 + elapsed;
            frame(&mut ui, &shell, now);
            let travel = hand
                .direction(offset(&ui, cat, now) - origin)
                .rem_euclid(cycle);
            assert!(
                travel >= previous && travel <= 2 * step,
                "{hand:?}, {elapsed}: {travel}"
            );
            previous = travel;
            assert_eq!(ui.screen(), Screen::Applications);
            assert_eq!(ui.modal(), None);
            assert_eq!(ui.page_offset(now), 0);
        }
        assert!(previous > step / 2, "release has visible inertia");
        assert_complete_cells(&ui, cat, 1460);
        assert_eq!(*ui.desktop().orbit(), before);
        assert!(!ui.editing());
        // A final skipped frame still reaches the endpoint, then idles.
        frame(&mut ui, &shell, 6000);
        assert!(!ui.needs_frame(6016));
    }
}

#[test]
fn touching_a_moving_shelf_stops_it_without_launching_or_entering_edit() {
    for hand in Handedness::ALL {
        let (shell, mut ui, cat) = animated(hand);
        swipe(&mut ui, &shell, cat, 1000, Phase::Up);
        frame(&mut ui, &shell, 1091);
        let frozen = offset(&ui, cat, 1091);
        assert_ne!(frozen, aligned(&ui, cat, frozen, 1091));
        let r = row(&ui, cat, 1091).nth(3).unwrap().icon;
        let (x, y) = center(r);
        ui.pointer(x, y, Phase::Down, &shell, 1092);
        assert_eq!(ui.pointer(x, y, Phase::Up, &shell, 1111), None);
        frame(&mut ui, &shell, 1400);
        assert_eq!(offset(&ui, cat, 1400), aligned(&ui, cat, frozen, 1400));
        assert_complete_cells(&ui, cat, 1400);
        assert_eq!(ui.modal(), None);
        assert!(!ui.editing());
        // The following real tap retains its usual action.
        let r = row(&ui, cat, 1400).nth(3).unwrap().icon;
        assert!(tap(&mut ui, &shell, r, 1500).is_some() || ui.modal().is_some());
    }
}

#[test]
fn pause_cancel_reduced_motion_and_low_do_not_leave_kinetic_motion() {
    for case in 0..5 {
        let (shell, mut ui, cat) = animated(Handedness::Right);
        if case == 2 {
            ui.activate(Action::ReducedMotion, 800);
        } else if case == 3 {
            ui.activate(Action::GraphicsMode(Mode::Low), 800);
        }
        if case == 0 {
            let y = row(&ui, cat, 1000).next().unwrap().icon.y + 26;
            ui.pointer(350, y, Phase::Down, &shell, 1000);
            ui.pointer(250, y, Phase::Move, &shell, 1040);
            ui.pointer(250, y, Phase::Up, &shell, 1200);
            frame(&mut ui, &shell, 1200);
        } else {
            swipe(
                &mut ui,
                &shell,
                cat,
                1000,
                if case == 1 { Phase::Cancel } else { Phase::Up },
            );
        }
        if case == 4 {
            ui.activate(Action::ReducedMotion, 1061);
        }
        frame(&mut ui, &shell, 1500);
        assert_complete_cells(&ui, cat, 1500);
        let frozen = offset(&ui, cat, 1500);
        frame(&mut ui, &shell, 1800);
        assert_eq!(offset(&ui, cat, 1800), frozen, "case {case}");
        if case == 1 {
            assert_eq!(frozen, 0, "Cancel restores its original position");
        }
    }
}

#[test]
fn a_coalesced_release_has_inertia_and_vertical_capture_keeps_the_library_owner() {
    let (shell, mut ui, cat) = animated(Handedness::Right);
    // This fixture needs actual vertical overflow: one shelf alone fits.
    let mut bytes = [0; gen_desktop::preferences::MAX_BYTES];
    let n = ui.encode_preferences(&mut bytes);
    let mut desktop = gen_desktop::Desktop::decode_preferences(&bytes[..n])
        .unwrap()
        .0;
    for (name, id) in [("Suite", 83), ("Autres", 84)] {
        let extra = desktop.create_category(None, name).unwrap();
        desktop
            .place_in_category(gen_app_contract::AppId([id; 32]), extra)
            .unwrap();
    }
    restore(&mut ui, &desktop);
    frame(&mut ui, &shell, 800);
    assert!(ui.library_scroll_max(800) > 0, "vertical overflow fixture");
    let y = row(&ui, cat, 1000).next().unwrap().icon.y + 26;
    ui.pointer(350, y, Phase::Down, &shell, 1000);
    ui.pointer(250, y, Phase::Up, &shell, 1060);
    frame(&mut ui, &shell, 1060);
    let origin = offset(&ui, cat, 1060);
    frame(&mut ui, &shell, 1091);
    assert!(offset(&ui, cat, 1091) > origin);
    let frozen = offset(&ui, cat, 1091);
    let before = ui.app_scroll_offset();
    ui.pointer(250, y, Phase::Down, &shell, 1092);
    ui.pointer(250, y - 60, Phase::Move, &shell, 1140);
    ui.pointer(250, y - 80, Phase::Up, &shell, 1160);
    frame(&mut ui, &shell, 1450);
    assert_eq!(offset(&ui, cat, 1450), aligned(&ui, cat, frozen, 1450));
    assert!(
        ui.app_scroll_offset() > before,
        "before={before}, after={}, max={}, y={y}, viewport={:?}",
        ui.app_scroll_offset(),
        ui.library_scroll_max(1450),
        ui.launcher_layout(1450).apps_viewport()
    );
    assert_eq!(ui.screen(), Screen::Applications);
    assert_eq!(ui.modal(), None);
}

#[test]
fn recapture_continues_from_the_visible_position_and_cancel_restores_it() {
    for hand in Handedness::ALL {
        let (shell, mut ui, cat) = animated(hand);
        swipe(&mut ui, &shell, cat, 1000, Phase::Up);
        frame(&mut ui, &shell, 1091);
        let frozen = offset(&ui, cat, 1091);
        let y = row(&ui, cat, 1091).next().unwrap().icon.y + 26;
        ui.pointer(250, y, Phase::Down, &shell, 1092);
        ui.pointer(210, y, Phase::Move, &shell, 1141);
        frame(&mut ui, &shell, 1141);
        let cycle = (ui.launcher_layout(1141).content.w / 5)
            * library_layout::section_items(ui.desktop().orbit(), Some(cat)).count() as i32;
        assert_eq!(
            offset(&ui, cat, 1141),
            (frozen + hand.direction(40)).rem_euclid(cycle)
        );
        ui.pointer(210, y, Phase::Cancel, &shell, 1160);
        frame(&mut ui, &shell, 1500);
        assert_eq!(offset(&ui, cat, 1500), aligned(&ui, cat, frozen, 1500));
        assert_complete_cells(&ui, cat, 1500);
        assert_eq!(ui.modal(), None);
    }
}

#[test]
fn collected_motion_time_is_independent_of_dispatch_delay_and_lock_stops_the_coast() {
    let (shell, mut direct, cat) = animated(Handedness::Right);
    let (_, mut delayed, _) = animated(Handedness::Right);
    let y = row(&direct, cat, 1000).next().unwrap().icon.y + 26;
    for (ui, lag) in [(&mut direct, 0), (&mut delayed, 400)] {
        for (x, phase, at) in [
            (350, Phase::Down, 1000),
            (280, Phase::Move, 1040),
            (250, Phase::Up, 1060),
        ] {
            ui.pointer_sample(x, y, phase, &shell, at, at + lag);
        }
        frame(ui, &shell, 1120 + lag);
    }
    assert_eq!(offset(&direct, cat, 1120), offset(&delayed, cat, 1520));
    direct.clear_private_view(1121);
    frame(&mut direct, &shell, 1600);
    direct.navigate(Screen::Applications, 1700);
    frame(&mut direct, &shell, 2000);
    let frozen = offset(&direct, cat, 2000);
    frame(&mut direct, &shell, 2300);
    assert_eq!(offset(&direct, cat, 2300), frozen);
}

#[test]
fn slow_drags_round_to_the_nearest_column_in_both_directions_and_across_the_loop() {
    for hand in Handedness::ALL {
        let (shell, mut ui, cat) = animated(hand);
        for (index, dx) in [-199, -112, -77, -41, -31, -17, 17, 31, 41, 77, 112, 199]
            .into_iter()
            .enumerate()
        {
            let at = 1000 + index as u64 * 500;
            let y = row(&ui, cat, at).next().unwrap().icon.y + 26;
            let origin = offset(&ui, cat, at);
            ui.pointer(240, y, Phase::Down, &shell, at);
            ui.pointer(240 + dx, y, Phase::Move, &shell, at + 40);
            ui.pointer(240 + dx, y, Phase::Up, &shell, at + 200);
            frame(&mut ui, &shell, at + 400);
            let expected = aligned(&ui, cat, origin + hand.direction(-dx), at + 400);
            assert_eq!(offset(&ui, cat, at + 400), expected, "{hand:?}, dx={dx}");
            assert_complete_cells(&ui, cat, at + 400);
            assert_eq!(ui.screen(), Screen::Applications);
        }
    }
}

fn hint_strokes(ui: &mut UiState, shell: &Shell, hints: [gen_ui::Rect; 2], now: u64) -> usize {
    use gen_graphics::{Command, MAX_COMMANDS, Primitive, SceneFrame};
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut arena, now);
    gen_ui::gpu_scene::SceneRenderer::default().render(&mut frame, ui, shell, now, 4);
    frame.commands().unwrap().iter().filter(|command| {
        matches!(command, Command::Draw(d) if d.primitive == Primitive::Line
            && d.parameters[4] == 384 && hints.iter().any(|hint| d.bounds.intersection(hint.inset(-2)) == d.bounds))
    }).count()
}

#[test]
fn two_subtle_hints_occupy_only_the_gutters_and_accept_row_swipes_in_both_hands() {
    for hand in Handedness::ALL {
        for side in 0..2 {
            let (shell, mut ui, cat) = animated(hand);
            let l = ui.launcher_layout(900);
            let header = (0..ui.library_item_count())
                .filter_map(|i| ui.library_placement(i, 900))
                .find(|p| p.category == Some(cat) && p.icon.h == 36)
                .unwrap()
                .icon;
            let hints = library_layout::shelf_hints(l, header);
            for hint in hints {
                assert_eq!(
                    hint.intersection(l.content).w,
                    0,
                    "no icon or label is covered"
                );
                assert_eq!(hint.intersection(library_layout::content_bounds(l)), hint);
                assert!(
                    library_layout::shelf_gesture_viewport(l)
                        .contains(center(hint).0, center(hint).1)
                );
            }
            assert_eq!(hint_strokes(&mut ui, &shell, hints, 900), 4);
            let (x, y) = center(hints[side]);
            assert_eq!(gen_ui::layout::hit_at(&ui, &shell, x, y, 1000), None);
            let dx = if side == 0 { 80 } else { -80 };
            ui.pointer(x, y, Phase::Down, &shell, 1000);
            ui.pointer(x + dx, y, Phase::Move, &shell, 1040);
            ui.pointer(x + dx, y, Phase::Up, &shell, 1060);
            frame(&mut ui, &shell, 1500);
            assert_ne!(offset(&ui, cat, 1500), 0);
            assert_complete_cells(&ui, cat, 1500);
            assert_eq!(
                (ui.screen(), ui.modal(), ui.page_offset(1500)),
                (Screen::Applications, None, 0)
            );
        }
    }
}

#[test]
fn hints_are_absent_when_the_shelf_fits_or_editing_owns_the_row() {
    let (shell, mut ui, cat) = animated(Handedness::Right);
    let l = ui.launcher_layout(900);
    let header = (0..ui.library_item_count())
        .filter_map(|i| ui.library_placement(i, 900))
        .find(|p| p.category == Some(cat) && p.icon.h == 36)
        .unwrap()
        .icon;
    let hints = library_layout::shelf_hints(l, header);
    let first = row(&ui, cat, 900).nth(2).unwrap().icon;
    hold(&mut ui, &shell, first, 1000);
    frame(&mut ui, &shell, 1600);
    assert_eq!(hint_strokes(&mut ui, &shell, hints, 1600), 0);
    ui.activate(Action::Orbit(gen_ui::OrbitAction::Done), 1700);
    let mut bytes = [0; gen_desktop::preferences::MAX_BYTES];
    let n = ui.encode_preferences(&mut bytes);
    let mut desktop = gen_desktop::Desktop::decode_preferences(&bytes[..n])
        .unwrap()
        .0;
    for id in [
        gen_app_contract::AppId([80; 32]),
        gen_app_contract::AppId([81; 32]),
    ] {
        desktop
            .reorder_library(gen_desktop::orbit::Item::App(id), None, 0)
            .unwrap();
    }
    restore(&mut ui, &desktop);
    frame(&mut ui, &shell, 2000);
    assert_eq!(
        library_layout::section_items(ui.desktop().orbit(), Some(cat)).count(),
        5
    );
    assert_eq!(hint_strokes(&mut ui, &shell, hints, 2000), 0);
}
