use gen_app_contract::{
    APP_CAPACITY, AppId, AppManifest, FIELD_CAPACITY, Permissions, Text, tasks::TaskIntent,
};
use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
#[path = "support/task_entry.rs"]
mod task_entry;
use gen_ui::{
    Action, AppMenuAction, Effect, Modal, Phase, Screen, UiState, gpu_scene::SceneRenderer,
};

fn frame(ui: &mut UiState, shell: &Shell, now: u64) {
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let mut scene = SceneFrame::new(&mut commands, 1);
    SceneRenderer::default().render(&mut scene, ui, shell, now, 4);
    scene
        .commands()
        .expect("bounded commands even with all task identities");
    SceneRenderer::submitted(ui, now);
}
fn install(shell: &mut Shell, byte: u8) -> AppId {
    let id = AppId([byte; 32]);
    shell
        .trusted_applications_mut()
        .activate_verified(
            id,
            [4; 32],
            AppManifest {
                target: None,
                bundle: Text::new(&format!("org.test.open-tasks.{byte}")).unwrap(),
                name: Text::new(&format!("Task {byte}")).unwrap(),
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
            0,
        )
        .unwrap();
    id
}
fn fixture() -> (Shell, UiState) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let ids: Vec<_> = (80..98).map(|byte| install(&mut shell, byte)).collect();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    for (index, id) in ids.into_iter().enumerate() {
        let now = 100 + index as u64 * 10;
        assert!(
            matches!(ui.activate(Action::Launch(id), now), Some(Effect::Task(TaskIntent::Open { app, .. })) if app == id)
        );
        ui.activate(Action::Home, now + 1);
    }
    frame(&mut ui, &shell, 600);
    assert_eq!(ui.open_task_count(), 18);
    assert_eq!(
        ui.open_task_scroll_offset(),
        0,
        "an unscrolled list keeps new MRU tasks visible"
    );
    (shell, ui)
}
fn scroll(ui: &mut UiState, shell: &Shell, now: u64) {
    let viewport = ui.open_task_layout(now).viewport;
    let (from, to) = if ui.screen() == Screen::Home {
        (
            (viewport.x + viewport.w - 24, viewport.y + viewport.h / 2),
            (viewport.x + 24, viewport.y + viewport.h / 2),
        )
    } else {
        (
            (viewport.x + viewport.w / 2, viewport.y + viewport.h - 24),
            (viewport.x + viewport.w / 2, viewport.y + 24),
        )
    };
    ui.pointer(from.0, from.1, Phase::Down, shell, now);
    ui.pointer(to.0, to.1, Phase::Move, shell, now + 60);
    ui.pointer(to.0, to.1, Phase::Up, shell, now + 100);
    frame(ui, shell, now + 400);
}
#[test]
fn home_live_bar_fades_with_search_and_retraces_an_interrupted_morph() {
    let alpha = |ui: &UiState, now| ui.open_tasks_opacity(ui.launcher_layout(now));
    for hand in gen_desktop::Handedness::ALL {
        let (shell, mut ui) = fixture();
        ui.activate(Action::Handedness(hand), 800);
        ui.activate(Action::ReducedMotion, 800);
        frame(&mut ui, &shell, 900);
        let ids: Vec<_> = (0..ui.open_task_count())
            .map(|i| ui.open_task_app(i))
            .collect();
        let poses: Vec<_> = ui.open_task_placements(900).collect();
        ui.activate(Action::Search, 1000);
        assert_eq!(alpha(&ui, 1000), 255, "no first-frame disappearance");
        let mut previous = 255;
        for now in (1000..=1400).step_by(16) {
            frame(&mut ui, &shell, now);
            let value = alpha(&ui, now);
            assert!(value <= previous);
            previous = value;
        }
        assert_eq!(previous, 0);
        ui.activate(Action::CloseSearch, 1500);
        assert_eq!(alpha(&ui, 1500), 0);
        for now in (1500..=1900).step_by(16) {
            frame(&mut ui, &shell, now);
            let value = alpha(&ui, now);
            assert!(value >= previous);
            previous = value;
        }
        assert_eq!(previous, 255, "no last-frame pop-in");
        assert_eq!(ui.open_task_placements(1900).collect::<Vec<_>>(), poses);
        ui.activate(Action::Search, 2000);
        let before = alpha(&ui, 2040);
        assert!(before > 0 && before < 255);
        ui.activate(Action::CloseSearch, 2040);
        assert_eq!(alpha(&ui, 2040), before, "interrupted opening");
        let before = alpha(&ui, 2080);
        ui.activate(Action::Search, 2080);
        assert_eq!(alpha(&ui, 2080), before, "interrupted closing");
        frame(&mut ui, &shell, 2400);
        assert_eq!(alpha(&ui, 2400), 0);
        assert_eq!(
            (0..ui.open_task_count())
                .map(|i| ui.open_task_app(i))
                .collect::<Vec<_>>(),
            ids
        );
        // Accessibility uses the same endpoints without adding idle work.
        ui.activate(Action::ReducedMotion, 2500);
        ui.activate(Action::CloseSearch, 2500);
        assert_eq!(alpha(&ui, 2500), 255);
        ui.activate(Action::Search, 2600);
        assert_eq!(alpha(&ui, 2600), 0);
    }
}

#[test]
fn task_lists_scroll_independently_from_the_library_and_widgets() {
    for screen in [Screen::Home, Screen::Applications, Screen::Widgets] {
        let (shell, mut ui) = fixture();
        ui.navigate(screen, 700);
        frame(&mut ui, &shell, 800);
        let apps = ui.app_scroll_offset();
        let widgets = ui.widget_scroll_offset();
        scroll(&mut ui, &shell, 1000);
        assert!(
            ui.open_task_scroll_offset() > 0,
            "task list moves on {screen:?}"
        );
        assert_eq!(ui.screen(), screen);
        assert_eq!(ui.modal(), None);
        assert_eq!(ui.app_scroll_offset(), apps);
        assert_eq!(ui.widget_scroll_offset(), widgets);
        assert_eq!(ui.open_task_count(), 18);
        if screen == Screen::Home {
            let l = ui.open_task_layout(1500);
            assert_eq!(
                l.scroll,
                l.snap_scroll(l.scroll),
                "settled strips align whole icon cells"
            );
        }
    }
}
#[test]
fn identity_anchor_survives_removing_a_preceding_task_and_grid_rail_round_trip() {
    let (shell, mut ui) = fixture();
    ui.navigate(Screen::Applications, 700);
    frame(&mut ui, &shell, 800);
    scroll(&mut ui, &shell, 1000);
    let anchor = ui
        .open_task_placements(1500)
        .min_by_key(|p| p.target.y)
        .unwrap();
    let preceding = ui.open_task_app(0).unwrap();
    assert_ne!(anchor.app, preceding);
    ui.activate(Action::CloseTask(preceding), 1500);
    let after = ui
        .open_task_placements(1500)
        .find(|placement| placement.app == anchor.app)
        .unwrap();
    assert_eq!(
        after.target, anchor.target,
        "removing an earlier identity cannot jump the visible anchor"
    );
    ui.navigate(Screen::Home, 1600);
    frame(&mut ui, &shell, 1700);
    assert!(
        ui.open_task_placements(1700)
            .any(|placement| placement.app == anchor.app)
    );
    ui.navigate(Screen::Widgets, 1800);
    frame(&mut ui, &shell, 1900);
    let returned = ui
        .open_task_placements(1900)
        .find(|placement| placement.app == anchor.app)
        .unwrap();
    let rail = ui.open_task_layout(1900);
    let index = (0..ui.open_task_count())
        .find(|i| ui.open_task_app(*i) == Some(anchor.app))
        .unwrap();
    let wanted = rail.item_top(index) + rail.viewport.y - anchor.target.y;
    assert_eq!(
        rail.scroll,
        wanted.clamp(0, rail.max_scroll()),
        "opposite order preserves the anchor offset within valid scroll bounds"
    );
    assert_eq!(
        returned.target.y,
        rail.viewport.y + rail.item_top(index) - rail.scroll
    );
    ui.navigate(Screen::Applications, 2000);
    frame(&mut ui, &shell, 2100);
    assert_eq!(
        ui.open_task_bounds(anchor.app, 2100).unwrap().y,
        anchor.target.y,
        "returning from a clamped opposite rail restores the original offset"
    );
}
#[test]
fn a_live_icon_opens_its_menu_and_closes_only_its_captured_identity() {
    let (shell, mut ui) = fixture();
    let placement = ui.open_task_placements(1000).next().unwrap();
    let (x, y) = (
        placement.icon.x + placement.icon.w / 2,
        placement.icon.y + placement.icon.h / 2,
    );
    ui.pointer(x, y, Phase::Down, &shell, 1000);
    frame(&mut ui, &shell, 1460);
    ui.pointer(x, y, Phase::Up, &shell, 1480);
    assert_eq!(ui.modal(), Some(Modal::AppMenu(placement.app)));
    assert_eq!(ui.app_menu_action(1), Some(AppMenuAction::Close));
    ui.key(gen_hal::KeyCode::Down, 1500);
    ui.key(gen_hal::KeyCode::Down, 1501);
    assert_eq!(
        ui.key(gen_hal::KeyCode::Enter, 1502),
        Some(Effect::Task(TaskIntent::Close(placement.app)))
    );
    assert_eq!(ui.open_task_count(), 17);
    assert!(ui.open_task_bounds(placement.app, 1600).is_none());
    assert_eq!(ui.modal(), None);
    assert_eq!(ui.screen(), Screen::Home);
}
#[test]
fn all_sixty_four_application_identities_fit_without_evicting_open_tasks() {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let installed = shell.applications().records().count();
    for index in installed..APP_CAPACITY {
        install(&mut shell, 80 + index as u8);
    }
    let ids: Vec<_> = shell
        .applications()
        .records()
        .map(|record| record.id)
        .collect();
    assert_eq!(ids.len(), APP_CAPACITY);
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    for (index, id) in ids.iter().copied().enumerate() {
        ui.activate(task_entry::native_action(id), 10 + index as u64 * 10);
        ui.activate(Action::Home, 11 + index as u64 * 10);
    }
    assert_eq!(ui.open_task_count(), APP_CAPACITY);
    let represented: Vec<_> = (0..APP_CAPACITY)
        .filter_map(|index| ui.open_task_app(index))
        .collect();
    for id in ids {
        assert_eq!(represented.iter().filter(|entry| **entry == id).count(), 1);
    }
    frame(&mut ui, &shell, 1000);
    ui.clear_private_view(1100);
    frame(&mut ui, &shell, 1200);
    assert_eq!(ui.open_task_count(), 0);
    assert_eq!(ui.open_task_scroll_offset(), 0);
    assert_eq!(ui.open_task_placements(1200).count(), 0);
}

#[test]
fn a_single_centered_task_resumes_by_tap_with_rendering_between_reports() {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.navigate(Screen::Applications, 100);
    frame(&mut ui, &shell, 500);
    ui.activate(Action::Launch(AppId::Camera), 600);
    frame(&mut ui, &shell, 1000);
    ui.activate(Action::Home, 1100);
    ui.navigate(Screen::Home, 1400);
    frame(&mut ui, &shell, 1800);
    assert_eq!(ui.screen(), Screen::Home);
    ui.notify("Vos préférences ont été appliquées.", 1850);
    let p = ui.open_task_placements(1900).next().unwrap();
    let notice = gen_ui::layout::notice(&ui, 1900).unwrap();
    assert!(notice.y + notice.h + 12 <= ui.open_task_layout(1900).viewport.y);
    let (x, y) = (p.icon.x + p.icon.w / 2, p.icon.y + p.icon.h / 2);
    assert_eq!(
        gen_ui::layout::hit_at(&ui, &shell, x, y, 1900),
        Some(Action::ResumeTask(AppId::Camera))
    );
    ui.pointer(x, y, Phase::Down, &shell, 1900);
    frame(&mut ui, &shell, 1916);
    assert!(matches!(
        ui.pointer(x, y, Phase::Up, &shell, 1950),
        Some(Effect::Task(TaskIntent::Open {
            app: AppId::Camera,
            ..
        }))
    ));
}

#[test]
fn upward_pull_from_the_overflowing_strip_opens_communication_without_losing_tasks() {
    for hand in gen_desktop::Handedness::ALL {
        let (shell, mut ui) = fixture();
        ui.activate(Action::Handedness(hand), 700);
        let p = ui.open_task_placements(900).next().unwrap();
        let (x, y) = (p.icon.x + p.icon.w / 2, p.icon.y + p.icon.h / 2);
        let count = ui.open_task_count();
        ui.pointer(x, y, Phase::Down, &shell, 1000);
        ui.pointer(x, y - 30, Phase::Move, &shell, 1040);
        assert_eq!(ui.modal(), Some(Modal::Communication));
        assert_eq!(ui.open_task_drop_target(1040), None);
        ui.pointer(x, 240, Phase::Up, &shell, 1120);
        frame(&mut ui, &shell, 1500);
        assert_eq!(ui.modal(), Some(Modal::Communication));
        assert_eq!(ui.open_task_count(), count);
    }
}

#[test]
fn downward_drop_closes_only_the_grabbed_app_and_keeps_the_capsule_geometry() {
    for hand in gen_desktop::Handedness::ALL {
        for coalesced in [false, true] {
            let (shell, mut ui) = fixture();
            ui.activate(Action::Handedness(hand), 700);
            let p = ui.open_task_placements(900).next().unwrap();
            let (x, y) = (p.icon.x + p.icon.w / 2, p.icon.y + p.icon.h / 2);
            let target = ui.launcher_layout(900).communication;
            let to = (target.x + target.w / 2, target.y + target.h / 2);
            let count = ui.open_task_count();
            ui.pointer(x, y, Phase::Down, &shell, 1000);
            if !coalesced {
                // First move is vertical even when the eventual drop is diagonal.
                ui.pointer(x, y + 26, Phase::Move, &shell, 1040);
                assert_eq!(ui.open_task_drop_target(1040), Some((target, false)));
                ui.pointer(to.0, to.1, Phase::Move, &shell, 1080);
                assert_eq!(ui.open_task_drop_target(1080), Some((target, true)));
                assert_eq!(
                    ui.open_task_count(),
                    count,
                    "hover alone must not close anything"
                );
                assert_eq!(ui.launcher_layout(1080).communication, target);
            }
            // A short horizontal gap keeps the coalesced release vertical-dominant.
            let to = if coalesced {
                (x.clamp(target.x + 1, target.x + target.w - 1), to.1)
            } else {
                to
            };
            assert_eq!(
                ui.pointer(to.0, to.1, Phase::Up, &shell, 1120),
                Some(Effect::Task(TaskIntent::Close(p.app)))
            );
            assert_eq!(ui.open_task_count(), count - 1);
            assert!(!(0..ui.open_task_count()).any(|i| ui.open_task_app(i) == Some(p.app)));
            assert_eq!(ui.open_task_drop_target(1120), None);
            assert_eq!(ui.pointer(to.0, to.1, Phase::Up, &shell, 1140), None);
            assert_eq!(ui.modal(), None);
        }
    }
}
#[test]
fn dropping_outside_cancelling_or_locking_never_closes_an_app() {
    for interruption in 0..3 {
        let (shell, mut ui) = fixture();
        ui.activate(Action::ReducedMotion, 800); // Exercise the animated return.
        let p = ui.open_task_placements(900).next().unwrap();
        let (x, y) = (p.icon.x + 26, p.icon.y + 26);
        let count = ui.open_task_count();
        ui.pointer(x, y, Phase::Down, &shell, 1000);
        ui.pointer(x, y + 28, Phase::Move, &shell, 1040);
        assert!(ui.open_task_drop_target(1040).is_some());
        if interruption == 2 {
            ui.clear_private_view(1060);
            assert_eq!(ui.open_task_drop_target(1060), None);
        } else {
            let phase = if interruption == 0 {
                Phase::Up
            } else {
                Phase::Cancel
            };
            assert_eq!(ui.pointer(x, y + 30, phase, &shell, 1080), None);
            assert_eq!(ui.open_task_count(), count);
            assert_eq!(
                ui.launcher_layout(1080).communication,
                ui.launcher_layout(900).communication
            );
            frame(&mut ui, &shell, 1500);
            assert!(!ui.animating(1501));
        }
        let deferred = ui.take_deferred_effect();
        assert!(
            deferred.is_none(),
            "unexpected deferred effect: {deferred:?}"
        );
    }
}

#[test]
fn an_icon_can_be_grabbed_again_during_its_cancelled_return() {
    let (shell, mut ui) = fixture();
    ui.activate(Action::ReducedMotion, 800);
    let p = ui.open_task_placements(900).next().unwrap();
    let (x, y) = (p.icon.x + p.icon.w / 2, p.icon.y + p.icon.h / 2);
    ui.pointer(x, y, Phase::Down, &shell, 1000);
    ui.pointer(x, y + 28, Phase::Move, &shell, 1040);
    ui.pointer(x, y + 28, Phase::Up, &shell, 1080);
    frame(&mut ui, &shell, 1100);
    let returning = ui
        .open_task_placements(1100)
        .find(|pose| pose.app == p.app)
        .unwrap();
    assert_ne!(returning.icon, p.icon, "return animation is still active");
    let point = (
        returning.icon.x + returning.icon.w / 2,
        returning.icon.y + returning.icon.h / 2,
    );
    assert_eq!(ui.open_task_hit(point.0, point.1, 1100), Some(p.app));
    ui.pointer(point.0, point.1, Phase::Down, &shell, 1100);
    ui.pointer(point.0, point.1 + 28, Phase::Move, &shell, 1120);
    frame(&mut ui, &shell, 1140);
    let target = ui.launcher_layout(1160).communication;
    assert_eq!(
        ui.pointer(
            target.x + target.w / 2,
            target.y + target.h / 2,
            Phase::Up,
            &shell,
            1160,
        ),
        Some(Effect::Task(TaskIntent::Close(p.app)))
    );
    assert_eq!(ui.open_task_count(), 17);
    frame(&mut ui, &shell, 1600);
    assert!(!ui.animating(1601));
}

#[test]
fn closing_across_a_row_boundary_reflows_the_surface_and_targets_together() {
    for count in [2, 6, 7] {
        let (shell, mut ui) = fixture();
        while ui.open_task_count() > count {
            ui.activate(Action::CloseTask(ui.open_task_app(count).unwrap()), 700);
        }
        ui.activate(Action::ReducedMotion, 800);
        frame(&mut ui, &shell, 900);
        let before = ui.open_task_layout(900).viewport;
        let p = ui.open_task_placements(900).next().unwrap();
        let x = p.icon.x + p.icon.w / 2;
        let y = p.icon.y + p.icon.h / 2;
        let target = ui.launcher_layout(900).communication;
        ui.pointer(x, y, Phase::Down, &shell, 1000);
        ui.pointer(x, y + 28, Phase::Move, &shell, 1040);
        assert_eq!(
            ui.pointer(
                target.x + target.w / 2,
                target.y + target.h / 2,
                Phase::Up,
                &shell,
                1080
            ),
            Some(Effect::Task(TaskIntent::Close(p.app)))
        );
        assert_eq!(ui.open_task_layout(1080).viewport, before);
        let end = ui.open_task_layout(1600).viewport;
        assert_ne!(end, before);
        for now in (1080..=1600).step_by(20) {
            frame(&mut ui, &shell, now);
            let l = ui.open_task_layout(now);
            assert!(l.viewport.h >= end.h && l.viewport.h <= before.h);
            assert_eq!(l.viewport.y + l.viewport.h + 16, target.y);
            for pose in ui.open_task_placements(now) {
                if pose.app != p.app && pose.target.intersection(l.viewport) == pose.target {
                    assert_eq!(
                        ui.open_task_hit(
                            pose.icon.x + pose.icon.w / 2,
                            pose.icon.y + pose.icon.h / 2,
                            now
                        ),
                        Some(pose.app)
                    );
                }
            }
        }
        assert_eq!(ui.open_task_count(), count - 1);
        assert!(!ui.animating(1601));
    }
}

#[test]
fn switching_directly_between_opposite_rails_retains_the_scrolled_identity() {
    for hand in gen_desktop::Handedness::ALL {
        let (shell, mut ui) = fixture();
        ui.activate(Action::Handedness(hand), 650);
        ui.navigate(Screen::Applications, 700);
        frame(&mut ui, &shell, 800);
        scroll(&mut ui, &shell, 1000);
        scroll(&mut ui, &shell, 1500);
        let anchor = ui
            .open_task_placements(2000)
            .min_by_key(|p| p.target.y)
            .unwrap();
        let order: Vec<_> = (0..ui.open_task_count())
            .map(|i| ui.open_task_app(i).unwrap())
            .collect();
        for (step, screen) in [
            Screen::Widgets,
            Screen::Applications,
            Screen::Home,
            Screen::Applications,
        ]
        .into_iter()
        .enumerate()
        {
            let at = 2100 + step as u64 * 500;
            ui.navigate(screen, at);
            frame(&mut ui, &shell, at + 100);
            let p = ui
                .open_task_placements(at + 100)
                .find(|p| p.app == anchor.app)
                .expect("same task remains visible across rail reversal");
            if screen != Screen::Home {
                assert_eq!(p.target.y, anchor.target.y, "{screen:?} with {hand:?}");
            }
            assert_eq!(
                (0..ui.open_task_count())
                    .map(|i| ui.open_task_app(i).unwrap())
                    .collect::<Vec<_>>(),
                order
            );
        }
    }
}

#[test]
fn the_top_application_rail_icon_resumes_the_identity_painted_at_that_position() {
    for hand in gen_desktop::Handedness::ALL {
        let (shell, mut ui) = fixture();
        ui.activate(Action::Handedness(hand), 650);
        let oldest = ui.open_task_app(ui.open_task_count() - 1).unwrap();
        ui.navigate(Screen::Applications, 700);
        frame(&mut ui, &shell, 800);
        let top = ui
            .open_task_placements(900)
            .min_by_key(|p| p.target.y)
            .unwrap();
        assert_eq!(top.app, oldest);
        let (x, y) = (top.icon.x + top.icon.w / 2, top.icon.y + top.icon.h / 2);
        assert_eq!(
            gen_ui::layout::hit_at(&ui, &shell, x, y, 900),
            Some(Action::ResumeTask(oldest))
        );
        ui.pointer(x, y, Phase::Down, &shell, 1000);
        assert!(
            matches!(ui.pointer(x,y,Phase::Up,&shell,1020),Some(Effect::Task(TaskIntent::Open {app,..})) if app==oldest)
        );
    }
}
