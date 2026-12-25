//! Run with the admitted desktop display environment as well as the mobile suite.
use gen_desktop::Handedness;
use gen_ui::{Action, Rect, Screen, UiState, launcher_space::LauncherLayout, layout};

fn fits(rect: Rect) -> bool {
    rect.intersection(layout::CANVAS) == rect
}

#[test]
fn desktop_columns_use_available_landscape_space_without_stretching_cells() {
    if !layout::desktop::ENABLED {
        return;
    }
    let apps = LauncherLayout::new(2048, 0);
    let widgets = LauncherLayout::new(0, 0);
    assert!(apps.content.w <= 896 && widgets.content.w <= 640);
    assert_eq!(layout::APP_COLUMNS, 6);
    assert_eq!(apps.app(0, 0).y, apps.app(5, 0).y);
    assert!(apps.app(6, 0).y > apps.app(5, 0).y);
    for rect in [
        apps.content,
        widgets.content,
        widgets.widget(0, 2, 0),
        apps.app(5, 0),
    ] {
        assert!(fits(rect));
    }
    let left = widgets.widget(0, 2, 0);
    let right = widgets.widget(2, 2, 0);
    assert!(left.x + left.w + 12 <= right.x);
    assert!(right.x + right.w <= widgets.widgets_viewport().x + widgets.widgets_viewport().w);
}

#[test]
fn desktop_lock_tools_share_their_translated_pointer_coordinates() {
    if !layout::desktop::ENABLED {
        return;
    }
    for hand in Handedness::ALL {
        for method in [
            gen_system::credential::Method::Pattern,
            gen_system::credential::Method::Pin,
            gen_system::credential::Method::Passphrase,
        ] {
            let l = layout::lock_screen::LockLayout::new(method, 1024, 0).handed(hand);
            let (x, y) = layout::setup::pattern_node(4);
            if method == gen_system::credential::Method::Pattern {
                assert_eq!(
                    l.tool_point(x + l.tool_offset_x, y + l.tool_offset_y),
                    Some((x, y))
                );
            }
            assert!(fits(l.surface) && fits(l.clock) && fits(l.recover));
            assert_eq!(l.surface.x + l.surface.w / 2, gen_ui::WIDTH as i32 / 2);
            let r = layout::power::cover_trigger(hand);
            assert!(fits(r));
            assert_eq!(
                r.x,
                hand.x(gen_ui::WIDTH as i32 - 68, 48, gen_ui::WIDTH as i32)
            );
        }
    }
}

#[test]
fn mouse_destinations_and_settings_share_rendered_hit_geometry() {
    if !layout::desktop::ENABLED {
        return;
    }
    let mut shell = gen_shell::Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.set_window_mode(gen_desktop::windows::Mode::Windowed, 0);
    for (action, r) in ui.desktop_dock() {
        assert!(fits(r));
        assert_eq!(
            layout::hit_at(&ui, &shell, r.x + r.w / 2, r.y + r.h / 2, 1000),
            Some(action)
        );
    }
    ui.navigate(Screen::Settings, 0);
    assert_eq!(ui.screen(), Screen::Home);
    assert_eq!(
        ui.modal(),
        Some(gen_ui::Modal::Application(
            gen_app_contract::AppId::Settings
        ))
    );
    let v = ui.settings_viewport(1000);
    let row = ui.settings_entries(1000).next().unwrap().1;
    assert_eq!(row.x, v.x);
    assert_eq!(row.w, v.w);
    let search = layout::settings::search(&ui);
    assert!(fits(search));
    assert_eq!(search.x, v.x);
    assert_eq!(search.w, v.w);
    assert_eq!(
        layout::hit_at(&ui, &shell, search.x + 60, search.y + 24, 1000),
        Some(Action::SettingsFocus)
    );
}

#[test]
fn pc_controls_extend_the_header_and_favorites_keep_their_identity_through_the_morph() {
    if !layout::desktop::ENABLED {
        return;
    }
    for hand in Handedness::ALL {
        let header = gen_ui::controls_layout::HeaderLayout::new(gen_ui::WIDTH as i32, hand);
        let projection = |progress| {
            gen_ui::controls_layout::ControlsLayout::for_viewport(
                header,
                progress,
                gen_ui::HEIGHT as i32,
                gen_ui::Font::Small,
                78,
                0,
            )
        };
        let closed = projection(0);
        let open = projection(1024);
        for index in 0..5 {
            assert_eq!(closed.favorite_slot(index), header.slot(index));
            assert!(open.favorite_slot(index).y >= layout::HEADER_HEIGHT);
        }
        for p in (0..=1024).step_by(16) {
            let current = projection(p);
            let surface = layout::desktop::overview_surface(p);
            assert!(fits(surface));
            assert_eq!(surface.y, 0);
            assert_eq!(surface.x + surface.w, gen_ui::WIDTH as i32);
            for index in 0..5 {
                let icon = current.favorite_slot(index);
                assert_eq!(icon.intersection(surface), icon, "p={p} icon={icon:?}");
                if index > 0 {
                    let previous = current.favorite_slot(index - 1);
                    assert!(previous.x + previous.w <= icon.x);
                }
            }
            assert_eq!(
                projection(p),
                current,
                "reversal keeps the same public pose"
            );
        }
        assert!(open.grid_viewport.y + open.grid_viewport.h < open.lock.y);
        assert_eq!(open.lock.y, open.power.y);
        assert!(open.lock.y + open.lock.h < open.brightness.y);
        assert!(layout::desktop::overview_widgets().w <= 1120);
    }
}

#[test]
fn pc_search_actions_fit_the_header_and_never_overlap_the_clock_or_loupe() {
    if !layout::desktop::ENABLED {
        return;
    }
    for controls in [0, 128, 512, 1024] {
        for progress in (0..=1024).step_by(8) {
            let h = layout::desktop::HeaderSearch::new(progress, controls);
            assert!(fits(h.field) && fits(h.clock) && fits(h.icon));
            assert!(h.clock.x >= 154);
            assert!(h.clock.x + h.clock.w + 12 <= h.field.x);
            assert!(h.field.x + h.field.w <= layout::desktop::overview_surface(controls).x - 16);
            if h.details_alpha() > 0 {
                assert!(fits(h.keyboard) && fits(h.close));
                assert!(h.icon.x + h.icon.w <= h.text.x);
                assert!(h.text.x + h.text.w <= h.keyboard.x);
                assert!(h.keyboard.x + h.keyboard.w <= h.close.x);
                assert_eq!(h.close.intersection(h.field), h.close);
            }
        }
    }
}

#[test]
fn desktop_control_columns_and_footer_stay_aligned_and_disjoint() {
    if !layout::desktop::ENABLED {
        return;
    }
    for hand in Handedness::ALL {
        let header = gen_ui::controls_layout::HeaderLayout::new(gen_ui::WIDTH as i32, hand);
        let l = gen_ui::controls_layout::ControlsLayout::for_viewport(
            header,
            1024,
            gen_ui::HEIGHT as i32,
            gen_ui::Font::Small,
            78,
            0,
        );
        assert_eq!(l.columns, 4);
        assert!(l.grid_viewport.w <= 720);
        for r in [
            l.favorites,
            l.grid_viewport,
            l.brightness,
            l.privacy,
            l.logo,
            l.clock,
            l.battery,
        ] {
            assert!(fits(r), "{r:?}");
        }
        assert_eq!(l.favorites.x, l.grid_viewport.x);
        assert_eq!(l.brightness.x, l.grid_viewport.x);
        assert_eq!(l.privacy.w, l.grid_viewport.w);
        assert!(l.favorites.y + l.favorites.h <= l.grid_viewport.y);
        for i in 0..5 {
            let r = l.favorite_slot(i);
            assert_eq!(r.y, l.favorite_slot(0).y);
            assert!(fits(r));
        }
        assert!(l.grid_viewport.y + l.grid_viewport.h < l.brightness.y);
    }
}

#[test]
fn centered_setup_and_credential_controls_process_real_pointer_contacts() {
    if !layout::desktop::ENABLED {
        return;
    }
    use gen_system::setup::{BootPhase, Projection, Stage};
    use gen_ui::{Effect, Phase};
    let shell = gen_shell::Shell::new();
    let first = layout::setup::welcome_option(0);
    let second = layout::setup::welcome_option(1);
    let hero = layout::setup::welcome_hero();
    assert!(hero.y + hero.h + 12 <= first.y);
    assert!(first.y + first.h < second.y);
    assert!(second.y + second.h <= layout::setup::next_at(0).y - 12);
    let mut ui = UiState::new();
    ui.system_projection(
        Projection {
            phase: BootPhase::FirstRun,
            ..Projection::LOADING
        },
        0,
    );
    let next = layout::desktop::form(layout::setup::next_at(0));
    ui.pointer(
        next.x + next.w / 2,
        next.y + next.h / 2,
        Phase::Down,
        &shell,
        1000,
    );
    ui.pointer(
        next.x + next.w / 2,
        next.y + next.h / 2,
        Phase::Up,
        &shell,
        1020,
    );
    assert_eq!(ui.setup_stage(), Some(Stage::Language));
    ui.system_projection(
        Projection {
            phase: BootPhase::Locked,
            method: gen_system::credential::Method::Pattern,
            ..Projection::LOADING
        },
        2000,
    );
    ui.key(gen_hal::KeyCode::Enter, 2100);
    let l = ui.lock_layout(3000);
    let (x, y) = layout::setup::pattern_node(0);
    ui.pointer(
        x + l.tool_offset_x,
        y + l.tool_offset_y,
        Phase::Down,
        &shell,
        3000,
    );
    for (node, time) in [(2, 3020), (5, 3040), (3, 3060)] {
        let (x, y) = layout::setup::pattern_node(node);
        ui.pointer(
            x + l.tool_offset_x,
            y + l.tool_offset_y,
            Phase::Move,
            &shell,
            time,
        );
    }
    let (x, y) = layout::setup::pattern_node(3);
    assert_eq!(
        ui.pointer(
            x + l.tool_offset_x,
            y + l.tool_offset_y,
            Phase::Up,
            &shell,
            3080
        ),
        Some(Effect::Unlock)
    );
    assert_eq!(ui.take_system_secrets().0.as_bytes(), [0, 1, 2, 5, 4, 3]);
}

#[test]
fn communication_scene_chrome_and_contacts_share_the_centered_column() {
    if !layout::desktop::ENABLED {
        return;
    }
    for hand in Handedness::ALL {
        let l = LauncherLayout::new(1024, 0)
            .with_handedness(hand)
            .with_communication(1024);
        let body = l.communication_body();
        assert_eq!(body.w, 480);
        assert_eq!(body.x + body.w / 2, gen_ui::WIDTH as i32 / 2);
        for r in [
            l.communication,
            l.communication_contact(0),
            l.communication_contact(1),
            l.communication_call_tab(2),
            l.communication_action(),
            l.search_slot(),
        ] {
            assert!(fits(r), "{r:?}");
            assert!(r.x >= body.x && r.x + r.w <= body.x + body.w);
        }
    }
}

#[test]
fn initial_desktop_window_is_centered_and_keeps_navigation_bars_available() {
    if !layout::desktop::ENABLED {
        return;
    }
    let work = gen_desktop::windows::desktop_work_area(gen_ui::WIDTH as i32, gen_ui::HEIGHT as i32);
    let frame = layout::desktop::initial_window(work, 0);
    assert!(frame.width <= 800 && frame.height <= 600);
    assert!((frame.x + frame.width / 2 - work.x - work.width / 2).abs() <= 1);
    assert!((frame.y + frame.height / 2 - work.y - work.height / 2).abs() <= 1);
    for ordinal in 0..8 {
        let f = layout::desktop::initial_window(work, ordinal);
        assert!(f.x >= work.x && f.y >= work.y);
        assert!(f.x + f.width <= work.x + work.width && f.y + f.height <= work.y + work.height);
    }
}

#[test]
fn automation_and_chrome_observe_the_same_opening_readiness() {
    if !layout::desktop::ENABLED {
        return;
    }
    let mut shell = gen_shell::Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.set_window_mode(gen_desktop::windows::Mode::Windowed, 0);
    assert!(!ui.desktop_window_interactive(gen_desktop::catalog::AppId::Notes, 0));
    ui.activate(Action::Launch(gen_desktop::catalog::AppId::Notes), 1000);
    assert!(
        ui.desktop_window(gen_desktop::catalog::AppId::Notes)
            .is_some()
    );
    assert!(!ui.desktop_window_interactive(gen_desktop::catalog::AppId::Notes, 1000));
    assert!(ui.desktop_window_interactive(gen_desktop::catalog::AppId::Notes, 2000));
    ui.minimize_desktop_window(gen_desktop::catalog::AppId::Notes, 2100);
    assert!(!ui.desktop_window_interactive(gen_desktop::catalog::AppId::Notes, 2200));
}

#[test]
fn pc_chrome_stays_compact_and_overview_cards_do_not_scale_their_height_with_width() {
    if !layout::desktop::ENABLED {
        return;
    }
    let display = gen_hal::display::ACTIVE;
    assert!(layout::HEADER_HEIGHT as usize * display.height / display.logical_height <= 80);
    for hand in Handedness::ALL {
        let h = gen_ui::controls_layout::HeaderLayout::new(gen_ui::WIDTH as i32, hand);
        let locked = h.without_clock();
        assert_eq!(locked.battery, h.battery);
        assert_eq!(h.logo.y + h.logo.h / 2, h.battery.y + h.battery.h / 2);
        assert!(h.battery.x > h.logo.x + h.logo.w);
    }
    let mut ui = UiState::new();
    ui.set_window_mode(gen_desktop::windows::Mode::Windowed, 0);
    ui.open(gen_ui::Modal::Controls, 0);
    let l = ui.launcher_layout(1000);
    assert!(l.widget_step() <= 96);
    let a = l.widget_sized(0, 2, 2, 0);
    assert!(a.h <= 180 && fits(a));
    assert!(l.content.x + l.content.w + 24 <= layout::desktop::overview_controls().x);
}
