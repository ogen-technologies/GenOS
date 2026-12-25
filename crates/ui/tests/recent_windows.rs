use gen_app_contract::{AppId, scene::*, tasks::TaskIntent};
use gen_builtin_apps::{Kind, Services, handle};
use gen_graphics::{Command, Draw, ImageId, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
#[path = "support/task_entry.rs"]
mod task_entry;
use gen_ui::{Action, Effect, Phase, Screen, UiState, gpu_scene::SceneRenderer, layout};

struct Store;
impl Services for Store {
    fn read(&mut self, _: &mut [u8]) -> Result<usize, gen_app_contract::AppError> {
        Err(gen_app_contract::AppError::NotFound)
    }
    fn write(&mut self, _: &[u8]) -> Result<(), gen_app_contract::AppError> {
        Ok(())
    }
    fn resource(
        &mut self,
        _: gen_app_contract::Resource,
    ) -> Result<(), gen_app_contract::AppError> {
        Err(gen_app_contract::AppError::Unsupported)
    }
}
fn frame(r: &mut SceneRenderer, ui: &mut UiState, shell: &Shell, now: u64) -> Vec<Command> {
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut arena, 1);
    r.render(&mut frame, ui, shell, now, 4);
    frame.commands().expect("bounded command budget").to_vec()
}
fn target(commands: &[Command], image: ImageId) -> Vec<Draw> {
    let mut active = ImageId::OUTPUT;
    commands
        .iter()
        .filter_map(|command| match command {
            Command::Begin { target, .. } => {
                active = *target;
                None
            }
            Command::Draw(draw) if active == image => Some(*draw),
            _ => None,
        })
        .collect()
}
fn open(ui: &mut UiState, kind: Kind, now: u64) {
    let Some(Effect::Task(TaskIntent::Open { request, .. })) =
        ui.activate(task_entry::native_action(kind.id()), now)
    else {
        panic!("native launch")
    };
    assert!(ui.complete_application(
        kind.id(),
        request,
        handle(kind, AppEvent::Resume, &mut Store),
        now + 1
    ));
}
fn home(ui: &mut UiState, shell: &Shell, now: u64) {
    let y = gen_ui::HEIGHT as i32 - 3;
    ui.pointer(240, y, Phase::Down, shell, now);
    ui.pointer(240, y - 140, Phase::Move, shell, now + 50);
    ui.pointer(240, y - 140, Phase::Up, shell, now + 100);
}
fn window_draw(commands: &[Command]) -> Draw {
    target(commands, ImageId::OUTPUT)
        .into_iter()
        .filter(|d| {
            (d.image == ImageId::SCENE || (9..15).contains(&d.image.0))
                && d.source == layout::tasks::WINDOW
        })
        .max_by_key(|d| d.bounds.w)
        .expect("window surface")
}

#[test]
fn window_motion_reuses_native_content_and_the_live_rail_needs_no_thumbnails() {
    let shell = Shell::new();
    for kind in [Kind::Notes, Kind::Camera, Kind::Atlas] {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        let mut renderer = SceneRenderer::default();
        open(&mut ui, kind, 1000);
        let original = target(&frame(&mut renderer, &mut ui, &shell, 1100), ImageId::SCENE);
        assert!(!original.is_empty());
        let warm = frame(&mut renderer, &mut ui, &shell, 1200);
        assert!(
            target(&warm, ImageId::SCENE).is_empty(),
            "stable window {kind:?}"
        );
        frame(&mut renderer, &mut ui, &shell, 1400);
        home(&mut ui, &shell, 1500);
        let exiting = frame(&mut renderer, &mut ui, &shell, 1600);
        let window = window_draw(&exiting);
        assert_eq!(window.image, ImageId::SCENE);
        assert!(window.bounds.w < layout::tasks::WINDOW.w);
        let committed = frame(&mut renderer, &mut ui, &shell, 2000);
        assert_eq!(ui.open_task_count(), 1);
        assert_eq!(
            ui.open_task_bounds(kind.id(), 2000).is_some(),
            ![AppId::Phone, AppId::Contacts, AppId::Messages].contains(&kind.id())
        );
        assert!(!committed.iter().any(|c| matches!(
            c,
            Command::Begin {
                target: ImageId(9..=14),
                ..
            }
        )));
        ui.activate(Action::ResumeTask(kind.id()), 2100);
        let restored = target(&frame(&mut renderer, &mut ui, &shell, 2200), ImageId::SCENE);
        assert_eq!(restored, original, "resumed live scene {kind:?}");
    }
}

#[test]
fn bottom_exit_uses_the_launcher_of_the_latest_task_activation() {
    let shell = Shell::new();
    for page in [Screen::Home, Screen::Applications, Screen::Widgets] {
        for id in [AppId::Settings, AppId::Phone] {
            let mut ui = UiState::new();
            ui.sync_applications(&shell);
            let mut r = SceneRenderer::default();
            ui.navigate(page, 0);
            frame(&mut r, &mut ui, &shell, 500);
            if id == AppId::Phone {
                open(&mut ui, Kind::Phone, 1000);
            } else {
                ui.activate(Action::Launch(id), 1000);
            }
            frame(&mut r, &mut ui, &shell, 1400);
            home(&mut ui, &shell, 1500);
            frame(&mut r, &mut ui, &shell, 2000);
            assert_eq!(ui.screen(), page);
            ui.navigate(Screen::Home, 2100);
            frame(&mut r, &mut ui, &shell, 2500);
            ui.navigate(Screen::Home, 2600);
            frame(&mut r, &mut ui, &shell, 3000);
            ui.activate(Action::ResumeTask(id), 3100);
            frame(&mut r, &mut ui, &shell, 3500);
            home(&mut ui, &shell, 3600);
            frame(&mut r, &mut ui, &shell, 4100);
            assert_eq!(
                ui.screen(),
                Screen::Home,
                "resuming a task must return to the current launcher"
            );
        }
    }
}

#[test]
fn same_query_returns_without_keyboard_and_an_old_task_cannot_borrow_a_new_query() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut renderer = SceneRenderer::default();
    ui.sync_applications(&shell);
    ui.open_search(100);
    for ch in "notes".chars() {
        ui.activate(Action::Character(ch), 400);
    }
    frame(&mut renderer, &mut ui, &shell, 500);
    open(&mut ui, Kind::Camera, 1000);
    frame(&mut renderer, &mut ui, &shell, 1400);
    home(&mut ui, &shell, 1500);
    frame(&mut renderer, &mut ui, &shell, 2000);
    assert!(ui.search_visible());
    assert_eq!(ui.query().as_str(), "notes");
    assert!(!ui.keyboard().visible());
    ui.navigate(Screen::Applications, 2100);
    assert!(
        ui.query().as_str().is_empty(),
        "changing context clears the old query"
    );
    frame(&mut renderer, &mut ui, &shell, 2500);
    ui.navigate(Screen::Home, 2600);
    ui.open_search(2700);
    for ch in "camera".chars() {
        ui.activate(Action::Character(ch), 2950);
    }
    ui.activate(Action::CloseSearch, 3000);
    frame(&mut renderer, &mut ui, &shell, 3000);
    frame(&mut renderer, &mut ui, &shell, 3250);
    ui.activate(Action::ResumeTask(AppId::Camera), 3300);
    frame(&mut renderer, &mut ui, &shell, 3500);
    home(&mut ui, &shell, 3600);
    frame(&mut renderer, &mut ui, &shell, 4100);
    assert_eq!(ui.screen(), Screen::Home);
    assert!(
        !ui.search_visible(),
        "the task's original search token is obsolete"
    );
    assert_eq!(ui.query().as_str(), "camera");
    assert!(!ui.keyboard().visible());
}

#[test]
fn settings_task_resume_keeps_the_actual_privacy_page_and_back_stack() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut r = SceneRenderer::default();
    ui.sync_applications(&shell);
    ui.navigate(Screen::Applications, 0);
    ui.activate(Action::Launch(AppId::Settings), 1000);
    frame(&mut r, &mut ui, &shell, 1400);
    ui.navigate(Screen::Privacy, 1500);
    ui.activate(Action::InspectApp(AppId::Notes), 1900);
    frame(&mut r, &mut ui, &shell, 2300);
    let page = ui.privacy_page();
    home(&mut ui, &shell, 2400);
    frame(&mut r, &mut ui, &shell, 2900);
    assert_eq!(ui.open_task_count(), 1);
    ui.activate(Action::ResumeTask(AppId::Settings), 3000);
    frame(&mut r, &mut ui, &shell, 3400);
    assert_eq!(ui.screen(), Screen::Privacy);
    assert_eq!(ui.privacy_page(), page);
    ui.close(3500);
    frame(&mut r, &mut ui, &shell, 3900);
    assert_eq!(ui.privacy_page(), gen_ui::PrivacyPage::Applications);
}

#[test]
fn a_pointer_down_during_entry_or_expansion_preserves_the_visible_window_geometry() {
    let shell = Shell::new();
    for opening in [true, false] {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        let mut r = SceneRenderer::default();
        open(&mut ui, Kind::Camera, 1000);
        let now = if opening {
            1080
        } else {
            frame(&mut r, &mut ui, &shell, 1400);
            home(&mut ui, &shell, 1500);
            1680
        };
        let before = target(&frame(&mut r, &mut ui, &shell, now), ImageId::OUTPUT);
        let y = if opening {
            gen_ui::HEIGHT as i32 - 3
        } else {
            300
        };
        ui.pointer(240, y, Phase::Down, &shell, now);
        let after = target(&frame(&mut r, &mut ui, &shell, now), ImageId::OUTPUT);
        // The foreground can already be its public icon after the 65% handoff.
        // Compare every presented draw, including its geometry and alpha,
        // instead of requiring an invisible private surface to remain sampled.
        assert_eq!(
            before, after,
            "recapture preserves the complete visible pose"
        );
    }
}

#[test]
fn more_than_three_background_apps_retain_their_scenes_without_per_frame_rebuilds() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    let mut r = SceneRenderer::default();
    let mut original = Vec::new();
    for (i, kind) in [
        Kind::Camera,
        Kind::Contacts,
        Kind::Messages,
        Kind::Phone,
        Kind::Notes,
        Kind::Atlas,
    ]
    .into_iter()
    .enumerate()
    {
        let now = 1000 + i as u64 * 1000;
        open(&mut ui, kind, now);
        let commands = frame(&mut r, &mut ui, &shell, now + 100);
        if i == 0 {
            original = target(&commands, ImageId::SCENE);
        }
        frame(&mut r, &mut ui, &shell, now + 400);
    }
    home(&mut ui, &shell, 8000);
    frame(&mut r, &mut ui, &shell, 8500);
    let commands = frame(&mut r, &mut ui, &shell, 8510);
    assert!(!commands.iter().any(|c| matches!(
        c,
        Command::Begin {
            target: ImageId(9..=14),
            ..
        }
    )));
    ui.activate(Action::ResumeTask(AppId::Camera), 8600);
    let restored = target(&frame(&mut r, &mut ui, &shell, 8700), ImageId::SCENE);
    assert_eq!(
        restored, original,
        "the oldest live scene must not be evicted after three apps"
    );
    r.invalidate();
    ui.clear_private_view(9000);
    let erased = frame(&mut r, &mut ui, &shell, 9010);
    assert_eq!(ui.open_task_count(), 0);
    for id in 9..15 {
        assert!(erased.contains(&Command::Begin {
            target: ImageId(id),
            clear: 0
        }));
    }
}

#[test]
fn display_budget_includes_all_bounded_software_surfaces() {
    assert_eq!(
        gen_hal::display::ACTIVE.compositor_bytes(),
        (gen_ui::CACHE_PIXELS + gen_ui::PIXELS) * 4
    );
    assert!(gen_hal::display::ACTIVE.compositor_bytes() < 16 * 1024 * 1024);
}

#[test]
fn software_window_return_settles_without_a_retained_surface_handoff() {
    let shell = Shell::new();
    for settings in [false, true] {
        let mut ui = UiState::new();
        ui.sync_applications(&shell);
        let mut pixels = vec![0; gen_ui::PIXELS];
        let mut cache = vec![0; gen_ui::CACHE_PIXELS];
        let mut renderer = gen_ui::Renderer::new(&mut cache).unwrap();
        ui.navigate(Screen::Applications, 0);
        if settings {
            ui.activate(Action::Launch(AppId::Settings), 1000);
        } else {
            open(&mut ui, Kind::Phone, 1000);
        }
        renderer.render(&mut pixels, &mut ui, &shell, 1400);
        home(&mut ui, &shell, 2000);
        renderer.render(&mut pixels, &mut ui, &shell, 2500);
        let settled = pixels.clone();
        let blurs = renderer.stats().backdrop_blurs;
        renderer.render(&mut pixels, &mut ui, &shell, 2501);
        assert_eq!(pixels, settled);
        assert_eq!(renderer.stats().backdrop_blurs, blurs);
        assert_eq!(ui.open_task_count(), 1);
        assert_eq!(ui.screen(), Screen::Applications);
    }
}

#[test]
fn the_current_library_scroll_is_restored_before_the_exit_animation() {
    use gen_app_contract::{AppManifest, FIELD_CAPACITY, Permissions, Text};
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    for i in 20..65 {
        shell
            .trusted_applications_mut()
            .activate_verified(
                AppId([i; 32]),
                [7; 32],
                AppManifest {
                    target: None,
                    bundle: Text::new(&format!("org.test.recent{i}")).unwrap(),
                    name: Text::literal("Application"),
                    description: Text::EMPTY,
                    version: 1,
                    abi: 4,
                    data_schema: 1,
                    icon_color: 0x88ccbb,
                    permissions: Permissions::NONE,
                    fields: [None; FIELD_CAPACITY],
                    integration: None,
                },
                [i; 32],
                1,
            )
            .unwrap();
    }
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    let mut r = SceneRenderer::default();
    ui.navigate(Screen::Applications, 0);
    ui.activate(Action::ToggleLibraryExpanded, 1);
    frame(&mut r, &mut ui, &shell, 500);
    let scroll = |ui: &mut UiState, now| {
        ui.pointer(240, 500, Phase::Down, &shell, now);
        ui.pointer(240, 300, Phase::Move, &shell, now + 100);
        ui.pointer(240, 300, Phase::Up, &shell, now + 400);
    };
    scroll(&mut ui, 600);
    frame(&mut r, &mut ui, &shell, 1100);
    let original = ui.app_scroll_offset();
    assert!(original > 0);
    open(&mut ui, Kind::Phone, 1200);
    frame(&mut r, &mut ui, &shell, 1600);
    home(&mut ui, &shell, 1700);
    frame(&mut r, &mut ui, &shell, 2200);
    scroll(&mut ui, 2300);
    frame(&mut r, &mut ui, &shell, 2800);
    assert!(ui.app_scroll_offset() > original);
    ui.navigate(Screen::Applications, 2900);
    frame(&mut r, &mut ui, &shell, 3300);
    let current = ui.app_scroll_offset();
    assert!(current > original);
    ui.activate(Action::ResumeTask(AppId::Phone), 3400);
    frame(&mut r, &mut ui, &shell, 3800);
    home(&mut ui, &shell, 3900);
    assert_eq!(
        ui.app_scroll_offset(),
        current,
        "the backdrop must already use the destination scroll"
    );
    frame(&mut r, &mut ui, &shell, 4400);
    assert_eq!(ui.screen(), Screen::Applications);
    assert_eq!(ui.app_scroll_offset(), current);
}

#[test]
fn dense_native_windows_keep_the_entry_within_the_gpu_command_budget() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    let mut r = SceneRenderer::default();
    let mut scene = AppScene::default();
    for (i, slot) in scene.nodes.iter_mut().enumerate() {
        *slot = Some(Node {
            id: i as u16 + 1,
            kind: NodeKind::TextArea,
            x: 24,
            y: 108,
            width: 432,
            height: 400,
            text: gen_app_contract::Text::new(&"a".repeat(96)).unwrap(),
            value: 0,
        });
    }
    assert!(scene.validate().is_ok());
    for (i, id) in [AppId::Camera, AppId::Atlas, AppId::Notes]
        .into_iter()
        .enumerate()
    {
        let now = 1000 + i as u64 * 500;
        let Some(Effect::Task(TaskIntent::Open { request, .. })) =
            ui.activate(Action::Launch(id), now)
        else {
            panic!("task")
        };
        assert!(ui.complete_application(id, request, scene, now));
        frame(&mut r, &mut ui, &shell, now + 400);
    }
    home(&mut ui, &shell, 3000);
    frame(&mut r, &mut ui, &shell, 3100);
    frame(&mut r, &mut ui, &shell, 3320);
    ui.pointer(340, 400, Phase::Down, &shell, 3500);
    ui.pointer(160, 400, Phase::Move, &shell, 3550);
    frame(&mut r, &mut ui, &shell, 3550);
    ui.pointer(160, 400, Phase::Up, &shell, 3600);
    frame(&mut r, &mut ui, &shell, 3900);
}

#[test]
fn closing_a_background_task_removes_only_its_identity_without_bitmap_copies() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    let mut renderer = SceneRenderer::default();
    for (i, kind) in [Kind::Camera, Kind::Atlas, Kind::Notes]
        .into_iter()
        .enumerate()
    {
        let now = 1000 + i as u64 * 1000;
        open(&mut ui, kind, now);
        frame(&mut renderer, &mut ui, &shell, now + 400);
    }
    home(&mut ui, &shell, 4000);
    frame(&mut renderer, &mut ui, &shell, 4500);
    assert!(matches!(
        ui.activate(Action::CloseTask(AppId::Notes), 4600),
        Some(Effect::Task(TaskIntent::Close(AppId::Notes)))
    ));
    let commands = frame(&mut renderer, &mut ui, &shell, 4600);
    assert_eq!(ui.open_task_count(), 2);
    assert!(ui.open_task_bounds(AppId::Notes, 4600).is_none());
    assert!(ui.open_task_bounds(AppId::Atlas, 4900).is_some());
    assert!(ui.open_task_bounds(AppId::Camera, 4900).is_some());
    assert!(!commands.iter().any(|c| matches!(
        c,
        Command::Begin {
            target: ImageId(9..=14),
            ..
        }
    )));
    ui.activate(Action::ResumeTask(AppId::Camera), 4700);
    assert!(!target(&frame(&mut renderer, &mut ui, &shell, 4800), ImageId::SCENE).is_empty());
}
