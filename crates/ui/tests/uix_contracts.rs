use gen_app_contract::scene::{AppScene, Node, NodeKind};
use gen_app_contract::store::{Catalogue, Intent, Listing, PackageReview};
use gen_app_contract::{AppId, AppManifest, Permissions, Text};
use gen_hal::KeyCode;
use gen_policy::Resource;
use gen_shell::Shell;
use gen_ui::{Action, Effect, Modal, Phase, PrivacyPage, Screen, UiState, layout};

fn ui() -> UiState {
    let mut ui = UiState::new();
    ui.activate(Action::ReducedMotion, 0);
    ui
}
fn tap(ui: &mut UiState, shell: &Shell, x: i32, y: i32, now: u64) -> Option<Effect> {
    ui.pointer(x, y, Phase::Down, shell, now);
    ui.pointer(x, y, Phase::Up, shell, now + 20)
}
fn swipe(ui: &mut UiState, shell: &Shell, now: u64) {
    ui.pointer(200, 660, Phase::Down, shell, now);
    ui.pointer(200, 440, Phase::Move, shell, now + 40);
    assert_eq!(ui.pointer(200, 302, Phase::Up, shell, now + 80), None);
}
fn manifest(i: u8) -> AppManifest {
    AppManifest {
        target: None,
        bundle: Text::new(&format!("test.example{i}")).unwrap(),
        name: Text::new(&format!("Application {i:02}")).unwrap(),
        description: Text::literal("Fixture"),
        version: 1,
        abi: 4,
        data_schema: 1,
        icon_color: 0xabcdef,
        permissions: Permissions::NONE.with(Resource::DataShare),
        fields: [None; gen_app_contract::FIELD_CAPACITY],
        integration: None,
    }
}
fn catalogue(count: usize) -> Catalogue {
    let mut catalogue = Catalogue::default();
    for (i, slot) in catalogue.items.iter_mut().take(count).enumerate() {
        *slot = Some(Listing {
            id: AppId([i as u8 + 20; 32]),
            artifact: [1; 32],
            publisher: [2; 32],
            name: Text::literal("Application"),
            description: Text::literal("Une application du catalogue"),
            version: 1,
            bytes: 1024,
        });
    }
    catalogue
}
fn review(trusted: bool) -> PackageReview {
    PackageReview {
        manifest: manifest(20),
        publisher: [2; 32],
        trusted,
        update: false,
    }
}

#[test]
fn settings_and_nested_panels_return_to_their_actual_entry_point() {
    let mut ui = ui();
    ui.navigate(Screen::Applications, 10);
    ui.navigate(Screen::Settings, 20);
    ui.navigate(Screen::Activity, 30);
    ui.close(40);
    assert_eq!(ui.screen(), Screen::Settings);
    ui.close(50);
    assert_eq!(ui.screen(), Screen::Applications);
    ui.navigate(Screen::Widgets, 60);
    ui.open(Modal::WidgetEditor(None), 70);
    ui.activate(Action::AddWidget(gen_desktop::data::Field::NotePreview), 80);
    assert!(matches!(ui.modal(), Some(Modal::WidgetEditor(Some(_)))));
    ui.close(90);
    assert_eq!(ui.modal(), Some(Modal::WidgetEditor(None)));
    ui.open(Modal::Controls, 100);
    ui.close(110);
    assert_eq!(ui.modal(), Some(Modal::WidgetEditor(None)));
    ui.close(120);
    assert_eq!(ui.screen(), Screen::Widgets);
    assert_eq!(ui.modal(), None);
}

#[test]
fn application_list_scrolls_preserves_position_and_prunes_removed_destinations() {
    let mut shell = Shell::new();
    shell.execute("unlock", 1, &mut String::new()).unwrap();
    for i in 20..45 {
        shell
            .trusted_applications_mut()
            .activate_verified(AppId([i; 32]), [7; 32], manifest(i), [i; 32], 1)
            .unwrap();
    }
    let mut ui = ui();
    ui.sync_applications(&shell);
    ui.navigate(Screen::Settings, 10);
    ui.open(Modal::InstalledApps, 20);
    swipe(&mut ui, &shell, 30);
    let offset = ui.list_scroll_offset();
    assert!(offset > 0);
    let Action::InspectApp(id) = layout::hit(&ui, &shell, 200, 324).unwrap() else {
        panic!("expected app row")
    };
    assert_eq!(tap(&mut ui, &shell, 200, 324, 200), None);
    assert_eq!(ui.privacy_page(), PrivacyPage::Application(id));
    ui.close(240);
    ui.close(250);
    assert_eq!(ui.modal(), Some(Modal::InstalledApps));
    assert_eq!(ui.list_scroll_offset(), offset);
    ui.activate(Action::InspectApp(id), 300);
    ui.open(Modal::ConfirmUninstall(id), 310);
    shell.trusted_applications_mut().uninstall(id, 1).unwrap();
    ui.sync_applications(&shell);
    assert_eq!(ui.modal(), Some(Modal::InstalledApps));
    assert_ne!(
        layout::hit(&ui, &shell, 240, 532),
        Some(Action::Uninstall(id))
    );
}

#[test]
fn settings_store_entry_requests_a_catalogue_without_bypassing_session_or_request_ownership() {
    let shell = Shell::new();
    let mut ui = ui();
    let page = Screen::Setting(gen_ui::settings::SettingsPage::Applications);
    ui.navigate(page, 10);
    let row = ui.settings_entry_target("apps.store", 20).unwrap();
    let x = row.x + row.w / 2;
    let y = row.y + row.h / 2;
    let action = layout::hit_at(&ui, &shell, x, y, 20).unwrap();
    assert_eq!(ui.activate(action, 20), None);
    assert_eq!(
        ui.modal(),
        None,
        "a temporary session cannot enter the Store"
    );
    ui.set_secure_storage(true);
    assert_eq!(
        ui.activate(action, 40),
        Some(Effect::Store(Intent::Refresh))
    );
    assert_eq!(ui.modal(), Some(Modal::Store));
    let request = ui.store_request_id();
    assert_eq!(
        ui.activate(action, 50),
        None,
        "only one request may be pending"
    );
    assert_eq!(ui.store_request_id(), request);
    ui.close(60);
    ui.store_catalogue(request, catalogue(1), 70);
    assert_eq!(ui.screen(), page);
    assert_eq!(ui.modal(), None, "a late catalogue cannot reopen the Store");
}

#[test]
fn late_store_responses_cannot_reopen_a_closed_view_or_replace_a_new_request() {
    let shell = Shell::new();
    let mut ui = ui();
    ui.set_secure_storage(true);
    ui.navigate(Screen::Settings, 10);
    ui.open(Modal::InstalledApps, 20);
    assert_eq!(
        ui.activate(Action::Store(Intent::Refresh), 30),
        Some(Effect::Store(Intent::Refresh))
    );
    let stale = ui.store_request_id();
    ui.close(40);
    ui.store_catalogue(stale, catalogue(1), 50);
    assert_eq!(ui.modal(), Some(Modal::InstalledApps));
    ui.activate(Action::Store(Intent::Refresh), 60);
    let current = ui.store_request_id();
    assert_ne!(stale, current);
    ui.store_catalogue(stale, catalogue(1), 70);
    assert_eq!(layout::hit(&ui, &shell, 220, 300), None);
    ui.store_catalogue(current, catalogue(1), 80);
    assert_eq!(
        layout::hit(&ui, &shell, 220, 300),
        Some(Action::Store(Intent::Select(0)))
    );
    assert_eq!(
        layout::hit(&ui, &shell, 340, layout::STORE_NEXT.y + 24),
        None
    );
    assert_eq!(
        layout::hit(&ui, &shell, 140, layout::STORE_BACK.y + 24),
        None
    );
    ui.activate(Action::Store(Intent::Select(0)), 90);
    assert_eq!(ui.modal(), Some(Modal::PackageReview));
    assert_eq!(
        ui.store_request_id(),
        current,
        "opening a listing does not download it"
    );
    assert_eq!(
        ui.activate(Action::Store(Intent::Download(0)), 91),
        Some(Effect::Store(Intent::Download(0)))
    );
    let selected = ui.store_request_id();
    ui.open(Modal::Controls, 100);
    ui.store_review(selected, review(false), 110);
    assert_eq!(ui.modal(), Some(Modal::Controls));
    ui.close(120);
    assert_eq!(ui.modal(), Some(Modal::PackageReview));
    assert!(!ui.header_interactive());
    assert_eq!(tap(&mut ui, &shell, 442, 30, 130), None);
    assert_eq!(ui.modal(), Some(Modal::PackageReview));
    ui.activate(Action::Store(Intent::ApprovePublisher), 160);
    let approval = ui.store_request_id();
    ui.store_review(selected, review(true), 170);
    assert_eq!(layout::hit(&ui, &shell, 308, 704), None);
    ui.store_review(approval, review(true), 180);
    assert_eq!(
        layout::hit(&ui, &shell, 308, 704),
        Some(Action::Store(Intent::Install))
    );
    ui.close(190);
    assert_eq!(ui.modal(), Some(Modal::Store));
}

#[test]
fn store_uses_local_version_and_artifact_before_offering_a_download() {
    use gen_app_contract::store::Availability;
    let mut shell = Box::new(Shell::new());
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let id = AppId([20; 32]);
    shell
        .trusted_applications_mut()
        .activate_verified(id, [2; 32], manifest(20), [1; 32], 0)
        .unwrap();
    let mut ui = ui();
    ui.set_secure_storage(true);
    ui.sync_applications(&shell);
    ui.activate(Action::Store(Intent::Refresh), 10);
    let request = ui.store_request_id();
    ui.store_catalogue(request, catalogue(1), 20);
    assert_eq!(ui.activate(Action::Store(Intent::Select(0)), 30), None);
    let listing = ui.store_listing().unwrap();
    assert_eq!(
        ui.store_availability(listing),
        Availability::Installed { version: 1 }
    );
    assert_eq!(ui.activate(Action::Store(Intent::Download(0)), 40), None);
    let button = ui.store_layout().install;
    assert_eq!(
        layout::hit(&ui, &shell, button.x + 32, button.y + 32),
        Some(Action::Launch(id))
    );
    let button = ui.store_layout().approve;
    assert_eq!(
        layout::hit(&ui, &shell, button.x + 32, button.y + 32),
        Some(Action::Open(Modal::ConfirmUninstall(id)))
    );
    ui.close(50);
    ui.activate(Action::Store(Intent::Refresh), 60);
    let mut page = catalogue(1);
    page.items[0].as_mut().unwrap().version = 2;
    ui.store_catalogue(ui.store_request_id(), page, 70);
    ui.activate(Action::Store(Intent::Select(0)), 80);
    assert_eq!(
        ui.store_availability(ui.store_listing().unwrap()),
        Availability::UpdateAvailable { version: 1 }
    );
    assert_eq!(
        ui.activate(Action::Store(Intent::Download(0)), 90),
        Some(Effect::Store(Intent::Download(0)))
    );
}

#[test]
fn native_scene_delivery_preserves_overlays_and_cannot_steal_navigation() {
    let mut ui = ui();
    let id = AppId::Notes;
    ui.open(Modal::Application(id), 10);
    ui.show_application(id, AppScene::default(), 20);
    ui.open(Modal::Controls, 30);
    ui.show_application(id, AppScene::default(), 40);
    assert_eq!(ui.modal(), Some(Modal::Controls));
    assert!(ui.application_visible());
    ui.close(50);
    assert_eq!(ui.modal(), Some(Modal::Application(id)));
    ui.navigate(Screen::Settings, 60);
    ui.show_application(id, AppScene::default(), 70);
    assert_eq!(ui.screen(), Screen::Settings);
    assert_eq!(ui.modal(), None);
}

#[test]
fn notices_capture_touch_and_unlock_cannot_be_dismissed_or_lose_keyboard_access() {
    let shell = Shell::new();
    let mut ui = ui();
    ui.open(Modal::Controls, 10);
    let r = layout::shortcut(&ui, 0, 10);
    assert!(layout::hit_at(&ui, &shell, r.x + 34, r.y + 34, 10).is_some());
    ui.notify("Réglage appliqué.", 20);
    let notice = layout::notice(&ui, 30).unwrap();
    assert_eq!(tap(&mut ui, &shell, notice.x + 20, notice.y + 14, 30), None);
    assert_eq!(
        tap(&mut ui, &shell, r.x + 34, r.y + 34, 60),
        Some(Effect::Control(gen_desktop::catalog::Control::Wifi))
    );
    ui.navigate(Screen::Home, 100);
    ui.set_secure_storage(true);
    ui.open(Modal::Unlock, 110);
    ui.key(KeyCode::Escape, 120);
    ui.close(130);
    assert_eq!(ui.modal(), Some(Modal::Unlock));
    assert!(!ui.header_interactive());
    assert_eq!(ui.device_screen(), gen_ui::DeviceScreen::Locked);
    let open = layout::lock_screen::OPEN;
    tap(
        &mut ui,
        &shell,
        open.x + open.w / 2,
        open.y + open.h / 2,
        200,
    );
    assert_eq!(ui.device_screen(), gen_ui::DeviceScreen::Challenge);
    let keys = gen_ui::keyboard::layout::KEY_COUNT;
    let (_, hide) = (0..keys)
        .filter_map(|i| gen_ui::keyboard::layout::key(i, gen_ui::keyboard::Layer::Letters))
        .find(|(key, _)| *key == gen_ui::keyboard::Key::Hide)
        .unwrap();
    tap(
        &mut ui,
        &shell,
        hide.x + hide.w / 2,
        hide.y + hide.h / 2,
        4000,
    );
    assert!(!ui.keyboard().visible());
    tap(&mut ui, &shell, 240, 314, 4100);
    assert!(ui.keyboard().visible());
}

#[test]
fn journal_scroll_exposes_older_entries_without_changing_policy() {
    let mut shell = Shell::new();
    shell.execute("unlock", 1, &mut String::new()).unwrap();
    for _ in 0..40 {
        shell.execute("try", 1, &mut String::new()).unwrap();
    }
    let events = shell.policy().audit().len();
    let mut ui = ui();
    ui.navigate(Screen::Activity, 10);
    ui.sync_applications(&shell);
    swipe(&mut ui, &shell, 50);
    assert!(ui.list_scroll_offset() > 0);
    assert_eq!(shell.policy().audit().len(), events);
    assert_eq!(tap(&mut ui, &shell, 200, 324, 200), None);
}

#[test]
fn native_text_stays_inside_its_node_on_both_short_and_long_labels() {
    let shell = Shell::new();
    let mut ui = ui();
    ui.open(Modal::Application(AppId::Notes), 0);
    let mut scene = AppScene::default();
    scene.nodes[0] = Some(Node {
        id: 1,
        kind: NodeKind::Label,
        x: 24,
        y: 100,
        width: 80,
        height: 48,
        text: Text::literal("X"),
        value: 0,
    });
    ui.show_application(AppId::Notes, scene, 1);
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut renderer = gen_ui::Renderer::new(&mut cache).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 500);
    let short = pixels.clone();
    scene.nodes[0].as_mut().unwrap().text = Text::new(&"X".repeat(90)).unwrap();
    ui.show_application(AppId::Notes, scene, 600);
    renderer.render(&mut pixels, &mut ui, &shell, 600);
    for (i, (&a, &b)) in short.iter().zip(&pixels).enumerate() {
        if !gen_ui::Rect::new(24, 228, 80, 48)
            .contains((i % gen_ui::WIDTH) as i32, (i / gen_ui::WIDTH) as i32)
        {
            assert_eq!(a, b, "text escaped its node at {i}");
        }
    }
}

#[test]
fn full_registry_and_long_app_content_fit_the_gpu_budget_under_controls() {
    use gen_app_contract::{APP_CAPACITY, FieldDeclaration, ValueKind};
    use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
    use gen_ui::gpu_scene::SceneRenderer;

    let mut shell = Shell::new();
    shell.execute("unlock", 1, &mut String::new()).unwrap();
    for i in 0..APP_CAPACITY - shell.applications().len() {
        let mut app = manifest(i as u8);
        app.name = Text::new(&"M".repeat(48)).unwrap();
        app.fields = core::array::from_fn(|n| {
            Some(FieldDeclaration {
                key: Text::new(&format!("field_{n}")).unwrap(),
                label: Text::new(&"M".repeat(32)).unwrap(),
                kind: ValueKind::Text,
                ttl_seconds: 60,
            })
        });
        shell
            .trusted_applications_mut()
            .activate_verified(AppId([20 + i as u8; 32]), [7; 32], app, [8; 32], 1)
            .unwrap();
    }
    assert_eq!(shell.applications().len(), APP_CAPACITY);
    let mut ui = ui();
    let mut renderer = SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut render = |ui: &mut UiState, now| {
        let mut frame = SceneFrame::new(&mut arena, 1);
        renderer.render(&mut frame, ui, &shell, now, 4);
        assert!(
            frame.commands().is_ok(),
            "command budget exceeded at {:?} / {:?}",
            ui.screen(),
            ui.modal()
        );
    };
    ui.navigate(Screen::Applications, 10);
    render(&mut ui, 20);
    for (i, modal) in [
        Modal::InstalledApps,
        Modal::DataSharing,
        Modal::AppFields(AppId([20; 32])),
        Modal::WidgetEditor(None),
    ]
    .into_iter()
    .enumerate()
    {
        let now = 1000 + i as u64 * 1000;
        ui.open(modal, now);
        render(&mut ui, now + 10);
        swipe(&mut ui, &shell, now + 20);
        render(&mut ui, now + 110);
        ui.open(Modal::Controls, now + 120);
        render(&mut ui, now + 130);
        ui.close(now + 140);
        ui.close(now + 150);
    }
    let id = AppId([20; 32]);
    ui.open(Modal::Application(id), 6000);
    let scene = AppScene {
        viewport: None,
        scroll: None,
        animations: [None; gen_app_contract::vector::ANIMATION_CAPACITY],
        navigation: Default::default(),
        chrome: Default::default(),
        title: Text::new(&"M".repeat(48)).unwrap(),
        nodes: core::array::from_fn(|i| {
            Some(Node {
                id: i as u16 + 1,
                kind: NodeKind::Label,
                x: 24,
                y: i as u16 * 18,
                width: 432,
                height: 18,
                text: Text::new(&"M".repeat(96)).unwrap(),
                value: 0,
            })
        }),
    };
    scene.validate().unwrap();
    ui.show_application(id, scene, 6010);
    render(&mut ui, 6020);
    ui.open(Modal::Controls, 6030);
    render(&mut ui, 6040);
}
