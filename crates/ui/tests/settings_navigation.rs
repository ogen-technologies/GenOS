//! Settings must keep navigation, projection acknowledgement and discovery in
//! agreement without putting services or private queries in the render loop.
#[path = "support/allocations.rs"]
mod allocations;
use gen_app_contract::AppId;
use gen_hal::KeyCode;
use gen_shell::Shell;
use gen_system::{
    locale::Language,
    setup::{BootPhase, Command, Projection, Settings},
    time::TimeZone,
};
use gen_ui::{
    Action, Effect, Phase, PrivacyPage, Renderer, Screen, UiState, layout,
    settings::{SettingsPage as Page, Slider, SystemPreference as Preference},
};
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
fn local() -> (Shell, UiState) {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    (shell, ui)
}
fn query(ui: &mut UiState, text: &str, now: u64) {
    ui.activate(Action::SettingsFocus, now);
    for (i, c) in text.chars().enumerate() {
        assert_eq!(ui.key(KeyCode::Character(c), now + i as u64 + 1), None);
    }
}
#[test]
fn root_categories_scroll_and_every_native_page_shares_its_visible_touch_targets() {
    let (shell, mut ui) = local();
    ui.navigate(Screen::Settings, 100);
    let first = ui.settings_entry_target("general", 100).unwrap();
    assert_eq!(
        layout::hit_at(&ui, &shell, first.x + 100, first.y + 30, 100),
        Some(Action::Navigate(Page::General.screen()))
    );
    let bottom = ui.settings_entry_target("widgets", 100).unwrap();
    assert!(bottom.y + bottom.h > ui.settings_viewport(100).y + ui.settings_viewport(100).h);
    for i in 0..20 {
        ui.key(KeyCode::Down, 110 + i);
    }
    let bottom = ui.settings_entry_target("widgets", 140).unwrap();
    assert_eq!(
        layout::hit_at(&ui, &shell, bottom.x + 100, bottom.y + 30, 140),
        Some(Action::Navigate(Page::WidgetData.screen()))
    );
    ui.key(KeyCode::Up, 150);
    let root_offset = ui.list_scroll_offset();
    ui.navigate(Page::General.screen(), 200);
    ui.navigate(Page::Keyboard.screen(), 300);
    ui.close(400);
    assert_eq!(ui.screen(), Page::General.screen());
    ui.close(500);
    assert_eq!(ui.screen(), Screen::Settings);
    assert_eq!(ui.list_scroll_offset(), root_offset);
    for page in Page::ALL {
        ui.navigate(page.screen(), 600);
        let back = layout::back(&ui);
        assert_eq!(
            layout::hit_at(&ui, &shell, back.x + 24, back.y + 24, 600),
            Some(Action::Close)
        );
        let area = ui.settings_viewport(600);
        for (_, r) in ui
            .settings_entries(600)
            .filter(|(_, r)| r.y >= area.y && r.y + r.h <= area.y + area.h)
        {
            // Informational and slider labels are intentionally non-actionable.
            if let Some(Action::Navigate(destination)) =
                layout::hit_at(&ui, &shell, r.x + 100, r.y + 30, 600)
            {
                assert_ne!(destination, ui.screen());
            }
        }
    }
}
#[test]
fn settings_save_is_acknowledged_failure_stays_in_its_page_and_parallel_saves_are_bounded() {
    let (_, mut ui) = local();
    let ready = Projection {
        phase: BootPhase::Ready,
        ..Projection::LOADING
    };
    ui.system_projection(ready, 100);
    ui.navigate(Page::Language.screen(), 200);
    let mut expected = Settings::DEFAULT;
    expected.language = Language::English;
    assert_eq!(
        ui.activate(
            Action::SystemPreference(Preference::Language(Language::English)),
            300
        ),
        Some(Effect::System(Command::Save(expected)))
    );
    assert_eq!(ui.language(), Language::French);
    assert_eq!(
        ui.activate(Action::SystemPreference(Preference::Hour24(false)), 301),
        None
    );
    ui.system_failed(350);
    assert_eq!(ui.screen(), Page::Language.screen());
    assert_eq!(ui.setup_stage(), None);
    assert_eq!(ui.language(), Language::French);
    assert_eq!(
        ui.activate(
            Action::SystemPreference(Preference::Language(Language::English)),
            400
        ),
        Some(Effect::System(Command::Save(expected)))
    );
    ui.system_projection(
        Projection {
            settings: expected,
            ..ready
        },
        450,
    );
    assert_eq!(ui.language(), Language::English);
    expected.hour_24 = false;
    assert_eq!(
        ui.activate(Action::SystemPreference(Preference::Hour24(false)), 500),
        Some(Effect::System(Command::Save(expected)))
    );
}
#[test]
fn local_search_handles_accents_navigates_without_applying_and_clears_on_lock() {
    let (_, mut ui) = local();
    ui.navigate(Screen::Settings, 100);
    query(&mut ui, "contraste", 200);
    assert!(ui.settings_result_count() > 0);
    assert_eq!(ui.activate(Action::SettingsResult(0), 400), None);
    assert_eq!(ui.screen(), Page::Accessibility.screen());
    assert!(!ui.preferences_revision().2);
    ui.close(500);
    assert_eq!(ui.screen(), Screen::Settings);
    assert_eq!(ui.settings_query(), "contraste");
    ui.revoke_private_content(600);
    assert_eq!(ui.settings_query(), "");
    assert_eq!(ui.settings_result_count(), 0);
    assert!(!ui.query_active());
    ui.navigate(Screen::Settings, 700);
    query(&mut ui, "éQuIlIbRé", 800);
    assert!(ui.settings_result_count() > 0);
    ui.activate(Action::SettingsResult(0), 1000);
    assert_eq!(ui.screen(), Page::Graphics.screen());
    assert_eq!(ui.graphics_mode(), gen_system::graphics::Mode::Maximum);
}
#[test]
fn installed_app_search_opens_its_real_privacy_page_and_returns_to_the_results() {
    let (_, mut ui) = local();
    ui.navigate(Screen::Settings, 100);
    query(&mut ui, "Notes", 200);
    assert_eq!(ui.settings_result_count(), 1);
    ui.activate(Action::SettingsResult(0), 400);
    assert_eq!(ui.screen(), Screen::Privacy);
    assert_eq!(ui.privacy_page(), PrivacyPage::Application(AppId::Notes));
    ui.close(500);
    assert_eq!(ui.screen(), Screen::Settings);
    assert_eq!(ui.settings_query(), "Notes");
}
#[test]
fn timezone_filter_reuses_the_iana_index_and_tap_selects_the_visible_city() {
    let (shell, mut ui) = local();
    ui.navigate(Page::TimeZone.screen(), 100);
    assert!(ui.list_scroll_offset() > 0);
    query(&mut ui, "new york", 200);
    assert_eq!(ui.list_scroll_offset(), 0);
    let area = ui.settings_viewport(400);
    let expected = TimeZone::find("America/New_York").unwrap();
    let action = layout::hit_at(&ui, &shell, area.x + 90, area.y + 30, 400).unwrap();
    assert_eq!(
        action,
        Action::SystemPreference(Preference::TimeZone(expected))
    );
    assert_eq!(ui.activate(action, 400), None);
    assert_eq!(ui.system_settings().timezone, expected);
}

#[test]
fn acknowledging_a_timezone_preference_keeps_its_search_input_owned_by_the_page() {
    let (_, mut ui) = local();
    let ready = Projection {
        phase: BootPhase::Ready,
        ..Projection::LOADING
    };
    ui.system_projection(ready, 100);
    ui.navigate(Page::TimeZone.screen(), 200);
    query(&mut ui, "new york", 300);
    let zone = TimeZone::find("America/New_York").unwrap();
    let Some(Effect::System(Command::Save(settings))) =
        ui.activate(Action::SystemPreference(Preference::TimeZone(zone)), 500)
    else {
        panic!("expected authenticated save");
    };
    ui.system_projection(Projection { settings, ..ready }, 600);
    assert!(ui.query_active());
    ui.key(KeyCode::Backspace, 700);
    assert_eq!(ui.settings_query(), "new yor");
}
#[test]
fn sliders_capture_only_the_track_and_keep_their_drag_when_the_pointer_leaves_it() {
    let (shell, mut ui) = local();
    ui.navigate(Page::Display.screen(), 100);
    let slider = ui.settings_slider(Slider::Brightness, 100).unwrap();
    let label = ui.settings_entry_target("brightness", 100).unwrap();
    assert_eq!(
        layout::hit_at(&ui, &shell, label.x + 100, label.y + 22, 100),
        None
    );
    ui.pointer(
        slider.track.x + 10,
        slider.track.y,
        Phase::Down,
        &shell,
        200,
    );
    ui.pointer(
        slider.track.x + 100,
        slider.track.y + 40,
        Phase::Move,
        &shell,
        220,
    );
    ui.pointer(
        slider.track.x + 100,
        slider.track.y + 40,
        Phase::Up,
        &shell,
        240,
    );
    assert_eq!(
        ui.desktop().brightness(),
        slider.value(slider.track.x + 100)
    );
    assert_eq!(ui.list_scroll_offset(), 0);
}

#[test]
fn privacy_returns_follow_the_actual_direct_or_list_entry_even_after_task_resume() {
    let (_, mut ui) = local();
    ui.navigate(Page::Privacy.screen(), 100);
    ui.activate(Action::PrivacySystem, 200);
    ui.close(300);
    assert_eq!(ui.screen(), Page::Privacy.screen());
    ui.navigate(Screen::Privacy, 400);
    ui.activate(Action::PrivacySystem, 500);
    ui.close(600);
    assert_eq!(ui.screen(), Screen::Privacy);
    assert_eq!(ui.privacy_page(), PrivacyPage::Applications);
    ui.navigate(Page::Applications.screen(), 700);
    ui.activate(Action::InspectApp(AppId::Notes), 800);
    ui.activate(Action::Home, 900);
    ui.activate(Action::ResumeTask(AppId::Settings), 1000);
    ui.close(1100);
    assert_eq!(ui.screen(), Page::Applications.screen());
}

#[test]
fn exiting_clears_search_indices_and_resuming_a_timezone_page_restores_the_full_list() {
    let (_, mut ui) = local();
    ui.navigate(Page::TimeZone.screen(), 100);
    query(&mut ui, "paris", 200);
    ui.activate(Action::Home, 300);
    assert_eq!(ui.settings_query(), "");
    assert_eq!(ui.settings_result_count(), 0);
    ui.activate(Action::ResumeTask(AppId::Settings), 400);
    assert_eq!(ui.screen(), Page::TimeZone.screen());
    assert_eq!(ui.settings_query(), "");
    ui.key(KeyCode::Down, 500);
    assert!(ui.list_scroll_offset() > 0);
    ui.navigate(Screen::Settings, 600);
    query(&mut ui, "notes", 700);
    assert_eq!(ui.settings_result_count(), 1);
    ui.activate(Action::Home, 800);
    ui.activate(Action::Launch(AppId::Settings), 900);
    ui.activate(Action::SettingsFocus, 1000);
    assert_eq!(ui.settings_result_count(), 0);
    ui.key(KeyCode::Enter, 1100);
    assert_eq!(ui.screen(), Screen::Settings);
}

#[test]
fn interrupted_native_settings_navigation_uses_the_same_route_clock_and_back_stack() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.navigate(Screen::Settings, 100);
    ui.navigate(Page::General.screen(), 600);
    assert!(ui.navigation_style(650).is_some());
    ui.close(680);
    assert_eq!(ui.screen(), Screen::Settings);
    assert!(ui.navigation_style(681).is_some());
    ui.navigate(Page::Display.screen(), 700);
    ui.navigate(Page::Graphics.screen(), 740);
    ui.close(780);
    assert_eq!(ui.screen(), Page::Display.screen());
    ui.close(820);
    assert_eq!(ui.screen(), Screen::Settings);
}
#[test]
fn all_native_settings_and_search_render_without_allocations_or_extra_scene_surfaces() {
    use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
    let (shell, mut ui) = local();
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let (_, counts) = allocations::measure(|| {
        for (i, (mode, page)) in gen_system::graphics::Mode::ALL
            .into_iter()
            .flat_map(|m| Page::ALL.into_iter().map(move |p| (m, p)))
            .enumerate()
        {
            let now = 1000 + i as u64 * 300;
            ui.activate(Action::GraphicsMode(mode), now);
            ui.navigate(page.screen(), now);
            renderer.render(&mut pixels, &mut ui, &shell, now + 100);
            renderer.render(&mut pixels, &mut ui, &shell, now + 101);
            let mut frame = SceneFrame::new(&mut arena, 1);
            gpu.render(&mut frame, &mut ui, &shell, now + 102, 4);
            assert!(frame.commands().unwrap().len() < MAX_COMMANDS);
        }
        ui.navigate(Screen::Settings, 26000);
        query(&mut ui, "confidentialité", 26100);
        renderer.render(&mut pixels, &mut ui, &shell, 26500);
        ui.activate(Action::SettingsClear, 26600);
        query(&mut ui, "nothing matches", 26700);
        renderer.render(&mut pixels, &mut ui, &shell, 27000);
        ui.revoke_private_content(27100);
        renderer.render(&mut pixels, &mut ui, &shell, 27500);
    });
    assert_eq!(counts, allocations::Counts::default());
}
