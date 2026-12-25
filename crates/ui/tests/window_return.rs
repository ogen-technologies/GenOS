use gen_app_contract::AppId;
use gen_shell::Shell;
use gen_ui::{Action, CACHE_PIXELS, PIXELS, Phase, PrivacyPage, Renderer, Screen, UiState};

#[test]
fn settings_returns_to_its_actual_launcher_without_a_last_frame_wallpaper_or_page_jump() {
    for screen in [Screen::Home, Screen::Applications, Screen::Widgets] {
        let shell = Shell::new();
        let mut ui = UiState::new();
        let mut pixels = vec![0; PIXELS];
        let mut cache = vec![0; CACHE_PIXELS];
        let mut renderer = Renderer::new(&mut cache).unwrap();
        ui.navigate(screen, 0);
        renderer.render(&mut pixels, &mut ui, &shell, 500);
        ui.activate(Action::Launch(AppId::Settings), 1000);
        renderer.render(&mut pixels, &mut ui, &shell, 1500);
        ui.close(1600);
        renderer.render(&mut pixels, &mut ui, &shell, 1919);
        let before = pixels.clone();
        renderer.render(&mut pixels, &mut ui, &shell, 1920);
        assert_eq!(ui.screen(), screen);
        // The icon itself morphs. Everywhere else the destination must already
        // be present, including the title and wallpaper at the bottom.
        for (x, y, w, h) in [(8, 80, 270, 40), (8, 600, 464, 80)] {
            for row in y..y + h {
                let start = row * gen_ui::WIDTH + x;
                assert_eq!(
                    &before[start..start + w],
                    &pixels[start..start + w],
                    "background cut on {screen:?}, row {row}"
                );
            }
        }
        // Settled launcher targets are immediately usable after the morph.
        if screen == Screen::Home {
            let r = ui.launcher_layout(1921).search;
            ui.pointer(r.x + r.w / 2, r.y + r.h / 2, Phase::Down, &shell, 1921);
            ui.pointer(r.x + r.w / 2, r.y + r.h / 2, Phase::Up, &shell, 1940);
            assert!(ui.search_active());
        }
    }
}

#[test]
fn settings_preserves_the_application_library_through_its_return() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut pixels = vec![0; PIXELS];
    let mut cache = vec![0; CACHE_PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    ui.navigate(Screen::Applications, 0);
    renderer.render(&mut pixels, &mut ui, &shell, 500);
    ui.activate(Action::Launch(AppId::Settings), 1000);
    renderer.render(&mut pixels, &mut ui, &shell, 1500);
    ui.close(1600);
    renderer.render(&mut pixels, &mut ui, &shell, 1919);
    let before = pixels.clone();
    renderer.render(&mut pixels, &mut ui, &shell, 1920);
    assert!(ui.radial_expanded());
    let favorite = ui.launcher_layout(1920).favorite(0);
    for y in favorite.y as usize..(favorite.y + favorite.h) as usize {
        let start = y * gen_ui::WIDTH + favorite.x as usize;
        assert_eq!(
            &before[start..start + favorite.w as usize],
            &pixels[start..start + favorite.w as usize],
            "the favorite must already be visible during return"
        );
    }
}

fn gpu_frame(ui: &mut UiState, shell: &Shell, now: u64) {
    let mut commands = vec![gen_graphics::Command::EMPTY; gen_graphics::MAX_COMMANDS];
    let mut frame = gen_graphics::SceneFrame::new(&mut commands, 1);
    gen_ui::gpu_scene::SceneRenderer::default().render(&mut frame, ui, shell, now, 4);
    frame.commands().unwrap();
    gen_ui::gpu_scene::SceneRenderer::submitted(ui, now);
}
fn bottom_exit(ui: &mut UiState, shell: &Shell, now: u64, delay: u64) {
    let y = gen_ui::HEIGHT as i32 - 3;
    ui.pointer(240, y, Phase::Down, shell, now);
    ui.pointer(240, y - 150, Phase::Move, shell, now + 80);
    ui.pointer(240, y - 150, Phase::Up, shell, now + delay);
    gpu_frame(ui, shell, now + delay + 400);
}
#[test]
fn task_resume_captures_current_view_folder_and_scroll_instead_of_original_provenance() {
    use gen_app_contract::{AppManifest, FIELD_CAPACITY, Permissions, Text};
    use gen_desktop::{Desktop, orbit::Item, preferences::MAX_BYTES};
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    for byte in 90..114 {
        shell
            .trusted_applications_mut()
            .activate_verified(
                AppId([byte; 32]),
                [4; 32],
                AppManifest {
                    target: None,
                    bundle: Text::new(&format!("org.test.return.{byte}")).unwrap(),
                    name: Text::literal("Scroll app"),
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
    }
    let mut desktop = Desktop::new();
    let work = desktop.group_favorite(AppId::Notes, "Work").unwrap();
    let child = desktop.create_folder(Some(work), "Writing").unwrap();
    desktop
        .place_shortcut(Item::App(AppId::Notes), Some(child))
        .unwrap();
    let mut bytes = [0; MAX_BYTES];
    let len = desktop.encode_preferences(&mut bytes, false, false);
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.restore_preferences(&bytes[..len]).unwrap();
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    ui.navigate(Screen::Applications, 100);
    ui.activate(Action::ToggleLibraryExpanded, 200);
    gpu_frame(&mut ui, &shell, 500);
    let area = ui.launcher_layout(600).apps_viewport();
    let x = area.x + area.w / 2;
    ui.pointer(x, area.y + area.h - 20, Phase::Down, &shell, 600);
    ui.pointer(x, area.y + 20, Phase::Move, &shell, 660);
    ui.pointer(x, area.y + 20, Phase::Up, &shell, 700);
    let scroll = ui.app_scroll_offset();
    assert!(scroll > 0);
    assert_eq!(ui.radial_level(), None);
    ui.activate(Action::Launch(AppId::Camera), 800);
    bottom_exit(&mut ui, &shell, 900, 120);
    ui.activate(Action::CenterHome, 1500);
    ui.activate(Action::ResumeTask(AppId::Camera), 1600);
    bottom_exit(&mut ui, &shell, 1700, 120);
    assert_eq!(ui.screen(), Screen::Home);
    ui.navigate(Screen::Applications, 2200);
    ui.activate(Action::Folder(work), 2300);
    ui.activate(Action::Folder(child), 2400);
    gpu_frame(&mut ui, &shell, 2500);
    assert_eq!(ui.radial_level(), Some(child));
    ui.activate(Action::Launch(AppId::Notes), 2600);
    bottom_exit(&mut ui, &shell, 2700, 120);
    for (index, resume_from) in [Screen::Home, Screen::Widgets, Screen::Applications]
        .into_iter()
        .enumerate()
    {
        let now = 4000 + index as u64 * 2000;
        ui.navigate(resume_from, now);
        if resume_from == Screen::Applications {
            ui.activate(Action::Folder(work), now + 50);
            ui.activate(Action::Folder(child), now + 100);
        }
        gpu_frame(&mut ui, &shell, now + 400);
        let folder = ui.radial_level();
        let scroll = ui.app_scroll_offset();
        ui.activate(Action::ResumeTask(AppId::Notes), now + 500);
        bottom_exit(&mut ui, &shell, now + 600, 600);
        assert_eq!(ui.screen(), resume_from);
        assert_eq!(ui.modal(), None);
        assert_eq!(ui.radial_level(), folder);
        assert_eq!(
            ui.app_scroll_offset(),
            scroll,
            "resume from {resume_from:?}"
        );
    }
}
#[test]
fn settings_task_resume_preserves_its_subroute_and_fresh_shortcuts_start_at_settings() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    ui.navigate(Screen::Widgets, 100);
    ui.activate(Action::Launch(AppId::Settings), 200);
    ui.activate(Action::InspectApp(AppId::Camera), 300);
    assert_eq!(ui.screen(), Screen::Privacy);
    assert_eq!(ui.privacy_page(), PrivacyPage::Application(AppId::Camera));
    bottom_exit(&mut ui, &shell, 400, 500);
    assert_eq!(ui.screen(), Screen::Widgets);
    ui.activate(Action::CenterHome, 1400);
    ui.activate(Action::ResumeTask(AppId::Settings), 1500);
    assert_eq!(ui.screen(), Screen::Privacy);
    assert_eq!(ui.privacy_page(), PrivacyPage::Application(AppId::Camera));
    bottom_exit(&mut ui, &shell, 1600, 120);
    assert_eq!(ui.screen(), Screen::Home);
    ui.activate(Action::CenterHome, 2400);
    ui.activate(Action::Launch(AppId::Settings), 2500);
    assert_eq!(ui.screen(), Screen::Settings);
    bottom_exit(&mut ui, &shell, 2600, 120);
    assert_eq!(
        ui.screen(),
        Screen::Home,
        "a fresh shortcut owns its new source view"
    );
}
#[test]
fn fresh_shortcuts_and_resumes_both_capture_the_current_return_view() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    ui.navigate(Screen::Applications, 100);
    ui.activate(Action::Launch(AppId::Notes), 200);
    bottom_exit(&mut ui, &shell, 300, 120);
    ui.activate(Action::CenterHome, 1000);
    ui.activate(Action::ResumeTask(AppId::Notes), 1100);
    bottom_exit(&mut ui, &shell, 1200, 500);
    assert_eq!(ui.screen(), Screen::Home);
    ui.activate(Action::CenterHome, 2200);
    ui.activate(Action::Launch(AppId::Notes), 2300);
    bottom_exit(&mut ui, &shell, 2400, 120);
    assert_eq!(ui.screen(), Screen::Home);
    assert_eq!(ui.modal(), None);
    assert_eq!(ui.open_task_count(), 1);
}

#[test]
fn opening_a_task_from_its_context_menu_returns_to_the_view_beneath_the_menu() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    ui.navigate(Screen::Applications, 100);
    ui.activate(Action::Launch(AppId::Notes), 200);
    bottom_exit(&mut ui, &shell, 300, 120);
    ui.activate(Action::CenterHome, 1000);
    gpu_frame(&mut ui, &shell, 1100);
    let icon = ui
        .open_task_placements(1200)
        .find(|placement| placement.app == AppId::Notes)
        .unwrap()
        .icon;
    let (x, y) = (icon.x + icon.w / 2, icon.y + icon.h / 2);
    ui.pointer(x, y, Phase::Down, &shell, 1200);
    gpu_frame(&mut ui, &shell, 1660);
    ui.pointer(x, y, Phase::Up, &shell, 1680);
    assert_eq!(ui.modal(), Some(gen_ui::Modal::AppMenu(AppId::Notes)));
    ui.key(gen_hal::KeyCode::Down, 1700);
    assert!(matches!(
        ui.key(gen_hal::KeyCode::Enter, 1701),
        Some(gen_ui::Effect::Task(
            gen_app_contract::tasks::TaskIntent::Open {
                app: AppId::Notes,
                ..
            }
        ))
    ));
    bottom_exit(&mut ui, &shell, 1800, 500);
    assert_eq!(ui.screen(), Screen::Home);
    assert_eq!(ui.modal(), None);
}
