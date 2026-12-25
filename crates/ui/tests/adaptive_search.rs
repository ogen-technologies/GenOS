use gen_desktop::{Handedness, search::SearchContext};
use gen_shell::Shell;
use gen_ui::{
    Action, Phase, Rect, Screen, UiState, launcher_space::LauncherLayout,
    search_layout::SearchLayout,
};

fn disjoint(a: Rect, b: Rect) -> bool {
    let overlap = a.intersection(b);
    overlap.w == 0 || overlap.h == 0
}
#[test]
fn broad_lens_corner_leads_sideways_and_finishes_compact_inside_the_rail() {
    for hand in Handedness::ALL {
        for direction in [-1, 1] {
            let home = LauncherLayout::new(1024, 0).with_handedness(hand);
            let first = LauncherLayout::new(1024 + direction * 128, 0).with_handedness(hand);
            let raised = LauncherLayout::new(1024 + direction * 800, 0).with_handedness(hand);
            let dx =
                (first.search.x + first.search.w / 2 - (home.search.x + home.search.w / 2)).abs();
            let dy = home.search.y + home.search.h / 2 - first.search.y - first.search.h / 2;
            assert!(dx > 3 * dy, "the initial tangent leads toward the rail");
            assert!(
                (first.search.x + first.search.w / 2 - (first.rail.x + first.rail.w / 2)).abs()
                    < (home.search.x + home.search.w / 2 - (first.rail.x + first.rail.w / 2)).abs()
            );
            assert!(raised.search.y + raised.search.h / 2 < first.search.y + first.search.h / 2);
            for progress in 896..=1024 {
                let l = LauncherLayout::new(1024 + direction * progress, 0).with_handedness(hand);
                assert_eq!(
                    l.search.x + l.search.w / 2,
                    l.rail.x + l.rail.w / 2,
                    "the complete rise stays inside the rail"
                );
                assert_eq!(l.search.intersection(l.rail), l.search);
                assert_eq!(l.search_icon().w, 20);
            }
        }
    }
}

#[test]
fn clock_retains_the_exact_original_morph_without_a_clearance_detour() {
    use gen_ui::launcher_space::{morph, physical_rect};
    for hand in Handedness::ALL {
        for direction in [-1, 1] {
            for progress in 0..=1024 {
                for push in [0, 17] {
                    let l = LauncherLayout::new(1024 + direction * progress, push)
                        .with_handedness(hand);
                    let rail_x = if direction > 0 {
                        0
                    } else {
                        gen_ui::WIDTH as i32 - 64
                    };
                    let expected = morph(
                        Rect::new(24, 112, gen_ui::WIDTH as i32 - 48, 96),
                        Rect::new(rail_x + 8, 152, 48, 72),
                        progress,
                    );
                    let mut expected = physical_rect(expected, hand);
                    expected.y += push;
                    assert_eq!(l.clock, expected, "{hand:?}, p={progress}");
                }
            }
        }
    }
}

fn old_lens_center(p: i32) -> (i32, i32) {
    let h = gen_ui::WIDTH as i32 / 2 - 32;
    let v = gen_ui::HEIGHT as i32 / 2 - 108;
    let travel = (h + v) * p / 1024;
    let (dx, dy) = if travel <= h - 24 {
        (travel, 0)
    } else if travel < h + 24 {
        let t = (travel - h + 24) * 1024 / 48;
        (
            h - 24 * (1024 - t).pow(2) / (1024 * 1024),
            24 * t.pow(2) / (1024 * 1024),
        )
    } else {
        (h, travel - h)
    };
    (
        gen_ui::WIDTH as i32 / 2 - dx,
        gen_ui::HEIGHT as i32 / 2 - dy,
    )
}

#[test]
fn broad_corner_shortens_the_path_and_passes_the_unchanged_clock_earlier() {
    let center = |p| {
        let l = LauncherLayout::new(1024 + p, 0);
        (l.search.x + l.search.w / 2, l.search.y + l.search.h / 2)
    };
    let length = |point: &dyn Fn(i32) -> (i32, i32)| -> f64 {
        (0..128)
            .map(|i| {
                let a = point(i * 8);
                let b = point((i + 1) * 8);
                f64::from(b.0 - a.0).hypot(f64::from(b.1 - a.1))
            })
            .sum()
    };
    assert!(length(&center) < length(&old_lens_center) * 0.85);
    let pass = |point: &dyn Fn(i32) -> (i32, i32)| {
        (0..=1024)
            .find(|p| {
                let l = LauncherLayout::new(1024 + p, 0);
                point(*p).1 < l.clock.y + l.clock.h / 2
            })
            .unwrap()
    };
    assert!(pass(&center) < pass(&old_lens_center));
    assert!(
        pass(&center) <= 600,
        "the lens passes before the clock finishes arriving"
    );
    for p in 1..=1024 {
        let a = center(p - 1);
        let b = center(p);
        assert!(b.0 <= a.0 && b.1 <= a.1);
        assert!((b.0 - a.0).abs() <= 3 && (b.1 - a.1).abs() <= 3);
    }
}

#[test]
fn home_anchors_center_the_strip_and_keep_search_and_communication_clear() {
    for hand in Handedness::ALL {
        let home = LauncherLayout::new(1024, 0).with_handedness(hand);
        assert_eq!(home.search.w, 104);
        assert_eq!(home.search.h, 104);
        assert_eq!(home.search.x + home.search.w / 2, gen_ui::WIDTH as i32 / 2);
        assert!(home.date.y + home.date.h <= home.clock.y);
        assert_eq!(
            home.communication.x + home.communication.w / 2,
            gen_ui::WIDTH as i32 / 2
        );
        assert_eq!(home.communication_gesture.y, gen_ui::HEIGHT as i32 * 3 / 4);
        for count in [0, 1, 4, 5, 13, 64] {
            let tasks = gen_ui::open_tasks::Layout::new(
                home.open_tasks_home,
                home.open_tasks_rail,
                0,
                count,
                0,
            );
            assert_eq!(
                tasks.viewport.x + tasks.viewport.w / 2,
                gen_ui::WIDTH as i32 / 2
            );
            assert!(tasks.viewport.y >= home.search.y + home.search.h);
            assert_eq!(
                tasks.viewport.y + tasks.viewport.h + 16,
                home.communication.y
            );
            assert!(disjoint(tasks.viewport, home.communication));
        }
    }
}

#[test]
fn every_search_step_reserves_space_before_entering_the_content_column() {
    for hand in Handedness::ALL {
        for (context, position, communication) in [
            (SearchContext::Applications(None), 2048, false),
            (SearchContext::Widgets, 0, false),
            (
                SearchContext::Communication(gen_app_contract::communication::Tab::Contacts),
                1024,
                true,
            ),
        ] {
            let base = LauncherLayout::new(position, 0)
                .with_handedness(hand)
                .with_communication(if communication { 1024 } else { 0 });
            let mut previous_inset = 0;
            for progress in 0..=1024 {
                let l = base.with_search_insertion(progress);
                let search = SearchLayout::for_launcher(context, base.search, progress, l);
                assert!(l.search_inset >= previous_inset);
                previous_inset = l.search_inset;
                if communication {
                    for target in [
                        l.clock,
                        l.communication_title(),
                        l.communication_close,
                        l.communication,
                    ] {
                        assert!(
                            disjoint(search.field, target),
                            "p={progress} {context:?} {hand:?}: {:?} overlaps {target:?}",
                            search.field
                        );
                    }
                } else {
                    assert!(
                        disjoint(
                            search.field,
                            Rect::new(l.content.x, l.content.y, l.content.w, 76)
                        ),
                        "p={progress} {context:?} {hand:?}"
                    );
                }
                assert!(
                    search.results.y
                        >= if communication {
                            l.communication_body().y
                        } else {
                            l.content.y + 90
                        }
                );
                assert!(search.results.y + search.results.h < gen_ui::keyboard::layout::PANEL.y);
                if progress == 0 {
                    assert_eq!(search.field, base.search);
                }
                if progress == 1024 {
                    assert_eq!(l.search_inset, 76);
                    assert_eq!(search.field, l.search_slot());
                }
            }
        }
    }
}

#[test]
fn side_rails_keep_search_first_above_the_apps_in_both_hands() {
    let shell = Shell::new();
    for hand in Handedness::ALL {
        for screen in [Screen::Applications, Screen::Widgets] {
            let mut ui = UiState::new();
            ui.activate(Action::ReducedMotion, 0);
            ui.activate(Action::Handedness(hand), 0);
            ui.navigate(screen, 10);
            let l = ui.launcher_layout(20);
            assert!(l.search.y + l.search.h < l.clock.y);
            assert!(l.search.y + l.search.h + 16 <= l.open_tasks_rail.y);
            assert!(l.open_tasks_rail.y + l.open_tasks_rail.h <= l.communication.y);
            assert!(l.clock.y + l.clock.h <= l.open_tasks_rail.y);
            assert_eq!(l.search.x + l.search.w / 2, l.rail.x + l.rail.w / 2);
            let point = (l.search.x + l.search.w / 2, l.search.y + l.search.h / 2);
            assert!(l.rail.contains(point.0, point.1));
            assert_eq!(
                gen_ui::layout::hit_at(&ui, &shell, point.0, point.1, 20),
                Some(Action::Search)
            );
            ui.pointer(point.0, point.1, Phase::Down, &shell, 20);
            ui.pointer(point.0, point.1, Phase::Up, &shell, 40);
            assert!(ui.search_active());
            assert_eq!(
                ui.search_layout(40).field,
                ui.launcher_layout(40).search_slot()
            );
        }
    }
}

#[test]
fn empty_side_search_keeps_content_targets_and_erasing_restores_them() {
    for hand in Handedness::ALL {
        let shell = Shell::new();
        for screen in [Screen::Applications, Screen::Widgets] {
            let mut ui = UiState::new();
            ui.sync_applications(&shell);
            ui.activate(Action::ReducedMotion, 0);
            ui.activate(Action::Handedness(hand), 0);
            ui.navigate(screen, 10);
            ui.open_search(20);
            let (rect, action) = if screen == Screen::Applications {
                let p = ui.library_placement(0, 20).unwrap();
                let gen_desktop::orbit::Item::App(id) = p.item else {
                    panic!("application")
                };
                (p.icon, Action::Launch(id))
            } else {
                (ui.widget_rect(0, 20).unwrap(), Action::EditWidget(0))
            };
            let point = (rect.x + rect.w / 2, rect.y + 20);
            assert_eq!(
                gen_ui::layout::hit_at(&ui, &shell, point.0, point.1, 30),
                Some(action)
            );
            ui.activate(Action::Character(' '), 40);
            assert_eq!(
                gen_ui::layout::hit_at(&ui, &shell, point.0, point.1, 40),
                Some(action)
            );
            for c in "zzzzzz".chars() {
                ui.activate(Action::Character(c), 50);
            }
            assert_eq!(ui.local_search_count(), 0);
            assert_eq!(
                gen_ui::layout::hit_at(&ui, &shell, point.0, point.1, 50),
                None
            );
            for _ in 0..6 {
                ui.activate(Action::Erase, 60);
            }
            assert!(ui.search_active());
            assert!(ui.keyboard().focused());
            assert_eq!(
                gen_ui::layout::hit_at(&ui, &shell, point.0, point.1, 60),
                Some(action)
            );
        }
    }
}

#[test]
fn physical_swipes_and_programmatic_navigation_reach_the_same_logical_space() {
    let shell = Shell::new();
    for hand in Handedness::ALL {
        for (screen, logical_delta) in [(Screen::Applications, -1), (Screen::Widgets, 1)] {
            let mut ui = UiState::new();
            ui.activate(Action::Handedness(hand), 0);
            let dx = hand.direction(logical_delta * 180);
            let y = gen_ui::layout::HEADER_HEIGHT + 180;
            ui.pointer(240, y, Phase::Down, &shell, 500);
            ui.pointer(240 + dx, y, Phase::Move, &shell, 560);
            ui.pointer(240 + dx, y, Phase::Up, &shell, 580);
            assert_eq!(ui.screen(), screen);
            assert!(!ui.search_active());
            assert!(!ui.keyboard().visible());
            let swiped = ui.launcher_layout(1000);
            ui.navigate(Screen::Home, 1100);
            ui.navigate(screen, 1500);
            assert_eq!(
                ui.page_position(1500),
                1024,
                "programmatic navigation starts at Home"
            );
            assert_eq!(ui.launcher_layout(1800), swiped);
        }
    }
}

#[test]
fn tapping_an_empty_rail_returns_home_and_ends_editing_in_both_hands() {
    let shell = Shell::new();
    for hand in Handedness::ALL {
        for screen in [Screen::Applications, Screen::Widgets] {
            for editing in [false, true] {
                let mut ui = UiState::new();
                ui.sync_applications(&shell);
                ui.activate(Action::Handedness(hand), 0);
                ui.navigate(screen, 0);
                if editing {
                    let l = ui.launcher_layout(500);
                    let viewport = if screen == Screen::Applications {
                        l.apps_viewport()
                    } else {
                        l.widgets_viewport()
                    };
                    let (x, y) = (viewport.x + 2, viewport.y + viewport.h - 2);
                    assert_eq!(ui.pointer(x, y, Phase::Down, &shell, 500), None);
                    let mut commands =
                        vec![gen_graphics::Command::EMPTY; gen_graphics::MAX_COMMANDS];
                    let mut frame = gen_graphics::SceneFrame::new(&mut commands, 950);
                    gen_ui::gpu_scene::SceneRenderer::default()
                        .render(&mut frame, &mut ui, &shell, 950, 4);
                    assert!(ui.editing(), "{screen:?}, {hand:?}: hold enters editing");
                    assert_eq!(ui.pointer(x, y, Phase::Up, &shell, 970), None);
                }
                let l = ui.launcher_layout(2000);
                let (x, y) = (l.rail.x + l.rail.w / 2, l.search.y + l.search.h + 8);
                assert!(l.rail.contains(x, y));
                assert!(!l.search.contains(x, y));
                assert!(!l.open_tasks_rail.contains(x, y));
                assert_eq!(
                    gen_ui::layout::hit_at(&ui, &shell, x, y, 2000),
                    Some(Action::CenterHome),
                    "{screen:?}, {hand:?}, editing={editing}: free rail owns Home"
                );
                assert_eq!(ui.pointer(x, y, Phase::Down, &shell, 2000), None);
                assert_eq!(ui.pointer(x, y, Phase::Up, &shell, 2020), None);
                assert_eq!(ui.screen(), Screen::Home);
                assert!(!ui.editing());
                assert_eq!(ui.modal(), None);
                assert!(!ui.search_active());
                assert_eq!(ui.launcher_layout(2500).progress, 0);
            }
        }
    }
}

#[test]
fn mirrored_search_retains_query_and_cancels_the_old_pointer_capture() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    ui.navigate(Screen::Applications, 10);
    ui.open_search(20);
    for c in "notes".chars() {
        ui.activate(Action::Character(c), 30);
    }
    let result = ui.search_layout(40).result(0, ui.local_search_count());
    ui.pointer(
        result.x + result.w / 2,
        result.y + 28,
        Phase::Down,
        &shell,
        40,
    );
    ui.activate(Action::Handedness(Handedness::Left), 50);
    assert_eq!(
        ui.pointer(
            result.x + result.w / 2,
            result.y + 28,
            Phase::Up,
            &shell,
            60
        ),
        None
    );
    assert_eq!(ui.query().as_str(), "notes");
    assert_eq!(ui.search_context(), SearchContext::Applications(None));
    assert!(ui.search_active());
    assert!(ui.keyboard().focused());
    let l = ui.search_layout(60);
    assert!(l.close.x < l.text.x);
    assert!(l.text.x + l.text.w <= l.icon.x);
}
