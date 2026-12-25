extern crate std;
use super::*;
use gen_desktop::windows::{Bounds, Mode, Placement};
fn fixture() -> (UiState, Shell) {
    let mut shell = Shell::new();
    shell
        .execute("unlock", 0, &mut alloc::string::String::new())
        .unwrap();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.set_window_mode(Mode::Windowed, 0);
    (ui, shell)
}
fn click(ui: &mut UiState, shell: &Shell, r: Rect, now: u64) -> Option<Effect> {
    ui.pointer(r.x + r.w / 2, r.y + r.h / 2, Phase::Down, shell, now);
    ui.pointer(r.x + r.w / 2, r.y + r.h / 2, Phase::Up, shell, now + 20)
}
fn open(ui: &mut UiState, id: AppId, at: u64) {
    let Some(Effect::Task(gen_app_contract::tasks::TaskIntent::Open { app, request })) =
        ui.activate(Action::Launch(id), at)
    else {
        panic!("native window open");
    };
    assert!(ui.complete_application(
        app,
        request,
        gen_app_contract::scene::AppScene::default(),
        at + 1
    ));
    ui.presented(at + 500);
}
#[test]
fn desktop_dock_routes_native_communication_deduplicates_and_blocks_root_horizontal_paging() {
    if !layout::desktop::ENABLED {
        return;
    }
    let (mut ui, shell) = fixture();
    for id in [AppId::Contacts, AppId::Messages, AppId::Notes] {
        open(&mut ui, id, 1000);
    }
    assert_eq!(ui.desktop_window_count(), 3);
    assert_eq!(
        ui.workspace.task(AppId::Contacts).unwrap().mount,
        workspace::AppMount::Window
    );
    assert_eq!(ui.desktop_dock().count(), 5);
    for id in [AppId::Contacts, AppId::Messages] {
        assert_eq!(
            ui.desktop_dock()
                .filter(|(a, _)| matches!(*a,Action::Launch(i)|Action::ResumeTask(i) if i==id))
                .count(),
            1
        );
    }
    ui.navigate(Screen::Home, 2000);
    ui.pointer(500, 250, Phase::Down, &shell, 2100);
    ui.pointer(150, 255, Phase::Move, &shell, 2200);
    ui.pointer(100, 255, Phase::Up, &shell, 2300);
    assert_eq!(ui.screen, Screen::Home);
    assert_eq!(ui.page_offset(2500), 0);
    let apps = ui.desktop_dock().last().unwrap().1;
    click(&mut ui, &shell, apps, 3000);
    assert_eq!(ui.screen, Screen::Applications);
    assert_eq!(ui.desktop_window_count(), 3);
    ui.key(gen_hal::KeyCode::Escape, 3500);
    assert_eq!(ui.screen, Screen::Home);
}
#[test]
fn settings_remains_a_trusted_window_with_all_routes_and_shared_pointer_geometry() {
    if !layout::desktop::ENABLED {
        return;
    }
    let (mut ui, shell) = fixture();
    ui.navigate(Screen::Applications, 0);
    ui.presented(500);
    ui.activate(Action::Launch(AppId::Settings), 600);
    ui.presented(900);
    assert_eq!(ui.desktop_apps_extent(900), 0);
    assert!(ui.desktop_window_interactive(AppId::Settings, 900));
    assert_eq!(ui.screen, Screen::Home);
    assert_eq!(ui.desktop_window_count(), 1);
    assert!(
        ui.take_viewport_request().is_none(),
        "host settings never dispatches an ELF viewport"
    );
    let search = layout::settings::search(&ui);
    click(&mut ui, &shell, search, 1000);
    assert!(ui.settings_searching());
    ui.key(gen_hal::KeyCode::Character('w'), 1100);
    assert_eq!(ui.settings_query(), "w");
    for page in crate::settings::SettingsPage::ALL {
        ui.navigate(page.screen(), 2000);
        assert_eq!(ui.settings_screen(), page.screen());
        assert_eq!(ui.desktop_window_count(), 1);
        let area = ui.settings_viewport(2500);
        let w = ui.desktop_window(AppId::Settings).unwrap().bounds;
        assert!(area.w > 0 && area.h > 0 && area.x >= w.x && area.x + area.w <= w.x + w.width);
    }
    ui.navigate(
        Screen::Setting(crate::settings::SettingsPage::Connections),
        3000,
    );
    let previous = ui.settings_screen();
    ui.navigate(Screen::Setting(crate::settings::SettingsPage::Wifi), 3200);
    let back = layout::settings::desktop(&ui).back;
    click(&mut ui, &shell, back, 3600);
    assert_eq!(ui.settings_screen(), previous);
    ui.open(Modal::Account, 4000);
    ui.restore_parent(4300);
    assert_eq!(ui.modal, Some(Modal::Application(AppId::Settings)));
    assert!(ui.desktop_canvas());
    ui.close_task(AppId::Settings, 4500);
    assert!(!ui.desktop_window_interactive(AppId::Settings, 4500));
    ui.advance(4660);
    ui.presented(4660);
    assert!(matches!(
        ui.take_deferred_effect(),
        Some(Effect::Task(gen_app_contract::tasks::TaskIntent::Close(
            AppId::Settings
        )))
    ));
    assert!(ui.desktop_window(AppId::Settings).is_none());
    assert_eq!(ui.modal, None);
    assert_eq!(ui.screen, Screen::Home);
    assert_eq!(ui.desktop_shell.settings, Screen::Settings);
}
#[test]
fn inactive_title_drag_captures_the_first_press_and_resize_edges_keep_the_opposite_anchor() {
    if !layout::desktop::ENABLED {
        return;
    }
    let (mut ui, shell) = fixture();
    open(&mut ui, AppId::Notes, 1000);
    open(&mut ui, AppId::Camera, 2000);
    let b = Bounds::new(80, 100, 560, 420);
    ui.desktop_windows.owner.place(AppId::Notes, b);
    ui.desktop_windows
        .owner
        .place(AppId::Camera, Bounds::new(660, 150, 500, 400));
    let r = ui.desktop_window_title_target(ui.desktop_window(AppId::Notes).unwrap());
    let (x, y) = (r.x + 20, r.y + 16);
    assert!(matches!(
        ui.pointer(x, y, Phase::Down, &shell, 3000),
        Some(Effect::Task(_))
    ));
    ui.pointer(x + 60, y + 35, Phase::Move, &shell, 3020);
    ui.pointer(x + 60, y + 35, Phase::Up, &shell, 3040);
    assert_eq!(
        ui.desktop_window(AppId::Notes).unwrap().bounds,
        Bounds::new(140, 135, 560, 420)
    );
    assert_eq!(ui.desktop_windows.owner.focused(), Some(AppId::Notes));
    // Each edge/corner owns the same geometry as painting. Cancellation
    // restores placement as well as size, including snapped windows.
    for (px, py, dx, dy) in [
        (2, 200, -24, 0),
        (558, 200, 24, 0),
        (200, 2, 0, -12),
        (200, 418, 0, -24),
        (2, 2, -24, -12),
        (558, 2, 24, -12),
        (2, 418, -24, -24),
        (558, 418, 24, -24),
    ] {
        ui.desktop_windows.owner.place(AppId::Notes, b);
        ui.pointer(b.x + px, b.y + py, Phase::Down, &shell, 4000);
        ui.pointer(b.x + px + dx, b.y + py + dy, Phase::Move, &shell, 4020);
        let changed = ui.desktop_window(AppId::Notes).unwrap().bounds;
        assert_ne!(changed, b, "edge ({px},{py})");
        if px == 2 {
            assert_eq!(changed.x + changed.width, b.x + b.width);
        }
        if py == 2 {
            assert_eq!(changed.y + changed.height, b.y + b.height);
        }
        ui.pointer(0, 0, Phase::Cancel, &shell, 4040);
        assert_eq!(ui.desktop_window(AppId::Notes).unwrap().bounds, b);
    }
    ui.desktop_windows.owner.snap(AppId::Notes, Placement::Left);
    let snapped = ui.desktop_window(AppId::Notes).unwrap();
    let r = ui.desktop_window_title_target(snapped);
    ui.pointer(r.x + 30, r.y + 16, Phase::Down, &shell, 5000);
    ui.pointer(r.x + 100, r.y + 50, Phase::Move, &shell, 5020);
    assert_eq!(
        ui.desktop_window(AppId::Notes).unwrap().placement,
        Placement::Floating
    );
    ui.pointer(0, 0, Phase::Cancel, &shell, 5040);
    assert_eq!(ui.desktop_window(AppId::Notes).unwrap(), snapped);
}
#[test]
fn header_logo_opens_overview_and_keeps_native_windows_and_catalogue_routes() {
    if !layout::desktop::ENABLED {
        return;
    }
    let (mut ui, shell) = fixture();
    let header = ui.header_layout();
    let logo = header.logo.inset(-6);
    ui.pointer(logo.x + 4, logo.y + 4, Phase::Move, &shell, 100);
    assert!(ui.desktop_hovered(Action::Desktop(DesktopAction::Overview), logo));
    assert_eq!(ui.desktop_tooltip(700).unwrap().1, ui.tr("Supervision"));
    click(&mut ui, &shell, logo, 800);
    assert_eq!(ui.modal, Some(Modal::Controls));
    assert_eq!(ui.header_layout(), header);
    ui.presented(1300);
    click(&mut ui, &shell, logo, 1400);
    ui.advance(1900);
    ui.presented(1900);
    assert_eq!(ui.modal, None);
    let applications = ui.desktop_dock().last().unwrap().1;
    click(&mut ui, &shell, applications, 2000);
    ui.presented(2500);
    assert_eq!(ui.screen, Screen::Applications);
    click(&mut ui, &shell, logo, 2600);
    assert_eq!(ui.modal, Some(Modal::Controls));
    ui.presented(3100);
    ui.close(3200);
    ui.advance(3700);
    ui.presented(3700);
    open(&mut ui, AppId::Notes, 4000);
    let window = ui.desktop_window(AppId::Notes).unwrap();
    click(&mut ui, &shell, logo, 4600);
    ui.presented(5100);
    assert_eq!(ui.modal, Some(Modal::Controls));
    assert_eq!(ui.desktop_window(AppId::Notes), Some(window));
    click(&mut ui, &shell, logo, 5200);
    ui.advance(5700);
    assert_eq!(ui.modal, Some(Modal::Application(AppId::Notes)));
}

#[test]
fn overview_keeps_header_fixed_and_widget_edits_owned_by_the_shared_board() {
    if !layout::desktop::ENABLED {
        return;
    }
    let (mut ui, shell) = fixture();
    let header = ui.header_layout();
    let overview = ui.desktop_dock().next().unwrap().1;
    click(&mut ui, &shell, overview, 1000);
    assert_eq!(ui.modal, Some(Modal::Controls));
    assert_eq!(ui.header_layout(), header);
    ui.presented(2000);
    let controls = ui.controls_layout(2000);
    let widgets = ui.launcher_layout(2000).content;
    assert!(widgets.x + widgets.w + 24 <= controls.grid_viewport.x);
    for (index, control) in ui.desktop.shortcuts().iter().copied().enumerate() {
        let Some(control) = control else { continue };
        let old = header.slot(index);
        assert_ne!(
            layout::hit_at(&ui, &shell, old.x + old.w / 2, old.y + old.h / 2, 2000),
            Some(Action::Control(control)),
            "a migrated shortcut has no stale header target"
        );
        let target = ui.control_rect(control, 2000);
        assert_eq!(
            layout::hit_at(
                &ui,
                &shell,
                target.x + target.w / 2,
                target.y + target.h / 2,
                2000
            ),
            Some(Action::Control(control))
        );
    }
    let wifi = ui.control_rect(Control::Wifi, 2000);
    ui.pointer(
        wifi.x + wifi.w / 2,
        wifi.y + wifi.h / 2,
        Phase::Move,
        &shell,
        2000,
    );
    assert!(ui.desktop_hovered(Action::Control(Control::Wifi), wifi));
    let notifications = ui.notifications_button(2000);
    assert_eq!(notifications.y, controls.lock.y);
    let r = ui.widget_rect(0, 2000).unwrap();
    ui.pointer(r.x + 30, r.y + 30, Phase::Down, &shell, 2100);
    ui.begin_hold(2600);
    assert!(ui.editing());
    assert!(ui.widget_surface_uncovered());
    ui.pointer(r.x + 30, r.y + 30, Phase::Cancel, &shell, 2620);
    ui.end_edit();
    ui.open_search(3000);
    assert!(ui.search_visible());
    assert_eq!(
        ui.search_context(),
        gen_desktop::search::SearchContext::Widgets
    );
    assert_eq!(ui.modal, Some(Modal::Controls));
}

#[test]
fn reversible_catalogue_motion_finishes_once_and_returns_to_idle() {
    if !layout::desktop::ENABLED {
        return;
    }
    let (mut ui, _) = fixture();
    ui.navigate(Screen::Applications, 1000);
    let opening = ui.desktop_apps_extent(1080);
    assert!((1..1024).contains(&opening));
    ui.navigate(Screen::Home, 1080);
    assert_eq!(ui.desktop_apps_extent(1080), opening);
    let closing = ui.desktop_apps_extent(1120);
    assert!(closing < opening);
    ui.navigate(Screen::Applications, 1120);
    assert_eq!(ui.desktop_apps_extent(1120), closing);
    assert!(ui.desktop_apps_extent(1160) > closing);
    ui.navigate(Screen::Home, 1400);
    assert!(ui.desktop_shell_final_frame(1620, 1610));
    ui.presented(2000);
    assert_eq!(ui.desktop_apps_extent(2000), 0);
    assert!(!ui.needs_frame(2000));
    let shell = core::mem::size_of::<DesktopShell>();
    let windows = core::mem::size_of::<desktop_windows::DesktopWindows>();
    assert!(
        shell <= 256 && windows <= 4096,
        "bounded shell metadata {shell}/{windows}"
    );
    std::eprintln!(
        "DesktopShell={shell}; DesktopWindows={windows}; UI={}",
        core::mem::size_of::<UiState>()
    );
}

#[test]
fn pc_header_search_expands_in_supervision_and_keeps_clock_and_actions_on_the_same_frame() {
    if !layout::desktop::ENABLED {
        return;
    }
    for screen in [Screen::Home, Screen::Applications, Screen::Widgets] {
        let (mut ui, shell) = fixture();
        ui.navigate(screen, 1000);
        ui.presented(1400);
        let closed = ui.desktop_header_search(1500);
        ui.open_search(1500);
        assert_eq!(ui.desktop_header_search(1500), closed);
        for now in [1500, 1516, 1548, 1580, 1820] {
            let h = ui.desktop_header_search(now);
            let search = ui.search_layout(now);
            assert_eq!(search.field, h.field);
            assert_eq!(search.icon, h.icon);
            assert_eq!(ui.header_layout_at(now).clock, h.clock);
            assert_eq!(
                ui.launcher_layout(now).search_progress,
                ui.search_progress(now)
            );
            assert!(h.clock.x + h.clock.w + 12 <= h.field.x);
            assert_eq!(h.icon.intersection(h.field), h.icon);
            if h.details_alpha() > 0 {
                assert_eq!(h.keyboard.intersection(h.field), h.keyboard);
                assert_eq!(h.close.intersection(h.field), h.close);
                assert!(h.icon.x + h.icon.w <= h.text.x);
                assert!(h.text.x + h.text.w <= h.keyboard.x);
                assert!(h.keyboard.x + h.keyboard.w <= h.close.x);
            }
        }
        assert!(ui.search_layout(1820).field.w > closed.field.w);
        assert_eq!(ui.search_layout(1820).progress, 1024);
        assert_eq!(
            ui.modal,
            if screen == Screen::Widgets {
                Some(Modal::Controls)
            } else {
                None
            }
        );
        ui.key(gen_hal::KeyCode::Character('n'), 1840);
        assert_eq!(ui.search_query().as_str(), "n");
        let button = ui.desktop_keyboard_button(1860);
        assert_eq!(
            layout::hit_at(&ui, &shell, button.x + 18, button.y + 18, 1860),
            Some(Action::ToggleKeyboard)
        );
        click(&mut ui, &shell, button, 1860);
        assert!(ui.keyboard.visible());
        let close = ui.search_layout(1900).close;
        click(&mut ui, &shell, close, 1900);
        let pose = ui.desktop_header_search(1940);
        let field = ui.search_layout(1940).field;
        assert_eq!(
            layout::hit_at(&ui, &shell, field.x + 12, field.y + 12, 1940),
            Some(Action::Search)
        );
        ui.open_search(1940);
        assert_eq!(
            ui.desktop_header_search(1940),
            pose,
            "reversal must not jump"
        );
        ui.close_search(2300);
        ui.advance(2700);
        ui.presented(2700);
        assert!(!ui.search_visible() && !ui.keyboard.focused());
        assert_eq!(ui.desktop_header_search(2700), closed);
        assert!(!ui.needs_frame(2700));
    }
}

#[test]
fn physical_search_preserves_focus_and_visual_keyboard_is_explicit_and_centered() {
    if !layout::desktop::ENABLED {
        return;
    }
    let (mut ui, shell) = fixture();
    ui.open_search(1000);
    ui.advance(1400);
    ui.presented(1400);
    assert!(ui.search_visible() && ui.keyboard.focused());
    assert!(
        !ui.keyboard.visible(),
        "mouse focus must not cover a PC with a mobile keyboard"
    );
    ui.key(gen_hal::KeyCode::Character('n'), 1420);
    assert!(!ui.keyboard.visible());
    let button = ui.desktop_keyboard_button(1500);
    assert_eq!(
        ui.desktop_shell_hit(button.x + 12, button.y + 12, 1500),
        Some(Action::ToggleKeyboard)
    );
    click(&mut ui, &shell, button, 1500);
    assert!(ui.keyboard.visible());
    let panel = crate::keyboard::layout::PANEL;
    assert_eq!(panel.x + panel.w / 2, crate::WIDTH as i32 / 2);
    assert!(panel.y + panel.h < crate::HEIGHT as i32 - gen_desktop::windows::DESKTOP_DOCK_BOTTOM);
    for i in 0..crate::keyboard::layout::KEY_COUNT {
        if let Some((key, r)) = ui.keyboard.key_at(i) {
            assert_eq!(r.intersection(panel), r);
            assert_eq!(
                crate::keyboard::layout::hit(&ui.keyboard, r.x + r.w / 2, r.y + r.h / 2),
                Some((key, r))
            );
            let a = crate::keyboard::layout::accent_panel(r, 5);
            assert!(a.x >= panel.x && a.x + a.w <= panel.x + panel.w);
        }
    }
    click(&mut ui, &shell, button, 1800);
    assert!(!ui.keyboard.visible() && ui.keyboard.focused());
}

#[test]
fn dock_order_is_creation_order_and_close_resume_cannot_drain_an_obsolete_close() {
    if !layout::desktop::ENABLED {
        return;
    }
    let (mut ui, _) = fixture();
    open(&mut ui, AppId::Notes, 1000);
    assert_eq!(
        ui.desktop_dock_alpha(Action::ResumeTask(AppId::Notes), 1000),
        0
    );
    assert_eq!(
        ui.desktop_dock_alpha(Action::ResumeTask(AppId::Notes), 1180),
        255
    );
    open(&mut ui, AppId::Camera, 2000);
    let apps = || {
        [
            Action::ResumeTask(AppId::Notes),
            Action::ResumeTask(AppId::Camera),
        ]
    };
    let ordered = |ui: &UiState| {
        ui.desktop_dock()
            .filter_map(|(a, _)| matches!(a, Action::ResumeTask(_)).then_some(a))
            .collect::<alloc::vec::Vec<_>>()
    };
    assert_eq!(ordered(&ui), apps());
    ui.desktop_windows.owner.focus(AppId::Notes);
    assert_eq!(ordered(&ui), apps(), "focus cannot move a mouse target");
    let old = ui.desktop_window(AppId::Notes).unwrap().id();
    assert!(ui.close_task(AppId::Notes, 3000).is_none());
    assert!(!ui.desktop_window_interactive(AppId::Notes, 3000));
    assert!(
        ui.take_deferred_effect().is_none(),
        "last visible frame precedes destruction"
    );
    open(&mut ui, AppId::Notes, 3050);
    assert_eq!(ui.desktop_window(AppId::Notes).unwrap().id(), old);
    ui.advance(3400);
    ui.presented(3400);
    assert!(
        ui.take_deferred_effect().is_none(),
        "resuming cancels the pending close"
    );
    assert!(ui.desktop_window_interactive(AppId::Notes, 3400));
    ui.close_task(AppId::Notes, 3500);
    ui.advance(3700);
    ui.presented(3700);
    assert!(matches!(
        ui.take_deferred_effect(),
        Some(Effect::Task(gen_app_contract::tasks::TaskIntent::Close(
            AppId::Notes
        )))
    ));
    assert!(ui.take_deferred_effect().is_none(), "one task close only");
    assert!(ui.desktop_window(AppId::Notes).is_none());
    open(&mut ui, AppId::Notes, 4000);
    assert_ne!(ui.desktop_window(AppId::Notes).unwrap().id(), old);
    ui.revoke_private_content(4100);
    assert!(ui.desktop_shell.hover.is_none());
    assert_eq!(ui.desktop_window_count(), 0);
}

#[test]
fn catalogue_enters_from_right_and_reverses_without_a_jump_or_vertical_drift() {
    if !layout::desktop::ENABLED {
        return;
    }
    let (mut ui, shell) = fixture();
    let target = layout::desktop::applications();
    assert_eq!(
        target.x + target.w,
        layout::desktop::work().x + layout::desktop::work().w - 16
    );
    ui.navigate(Screen::Applications, 1000);
    let entering = ui.launcher_layout(1080).content;
    assert!(entering.x > target.x);
    assert_eq!(entering.y, target.y);
    ui.navigate(Screen::Home, 1080);
    assert_eq!(ui.launcher_layout(1080).content, entering);
    assert!(ui.launcher_layout(1120).content.x > entering.x);
    let reversed = ui.launcher_layout(1120).content;
    ui.navigate(Screen::Applications, 1120);
    assert_eq!(ui.launcher_layout(1120).content, reversed);
    assert!(ui.launcher_layout(1160).content.x < reversed.x);
    ui.advance(1600);
    ui.presented(1600);
    assert_eq!(ui.launcher_layout(1600).content.x, target.x);
    if target.x > 40 {
        let r = Rect::new(12, 200, 20, 20);
        assert_eq!(
            ui.desktop_shell_hit(22, 210, 1700),
            Some(Action::Desktop(DesktopAction::Applications))
        );
        click(&mut ui, &shell, r, 1700);
        assert_eq!(ui.screen, Screen::Home);
    }
    ui.activate(Action::ReducedMotion, 2000);
    ui.navigate(Screen::Applications, 2100);
    assert_eq!(ui.desktop_apps_extent(2100), 1024);
    assert_eq!(ui.launcher_layout(2100).content.x, target.x);
    ui.navigate(Screen::Home, 2200);
    assert_eq!(ui.desktop_apps_extent(2200), 0);
}
