use gen_app_contract::Text;
use gen_app_contract::communication::{CallFilter, CallsPage, Contact, Projection, Route, Tab};
use gen_shell::Shell;
use gen_ui::{Action, Effect, Phase, Screen, UiState, launcher_space::LauncherLayout, layout};

#[derive(Default)]
struct PhoneStore {
    bytes: Option<Vec<u8>>,
    resources: Vec<gen_app_contract::Resource>,
}
impl gen_builtin_apps::Services for PhoneStore {
    fn read(&mut self, out: &mut [u8]) -> Result<usize, gen_app_contract::AppError> {
        let bytes = self
            .bytes
            .as_ref()
            .ok_or(gen_app_contract::AppError::NotFound)?;
        out[..bytes.len()].copy_from_slice(bytes);
        Ok(bytes.len())
    }
    fn write(&mut self, bytes: &[u8]) -> Result<(), gen_app_contract::AppError> {
        self.bytes = Some(bytes.to_vec());
        Ok(())
    }
    fn telephony_intent(
        &mut self,
    ) -> Result<gen_app_contract::telephony_request::IntentId, gen_app_contract::AppError> {
        gen_app_contract::telephony_request::IntentId::from_bytes([1; 16])
    }
    fn telephony_submit_intent(
        &mut self,
        intent: gen_app_contract::telephony_request::IntentId,
        request: &gen_app_contract::telephony_request::Request,
    ) -> Result<u64, gen_app_contract::AppError> {
        let kind = if matches!(
            request,
            gen_app_contract::telephony_request::Request::Dial { .. }
        ) {
            3
        } else {
            5
        };
        let saved =
            gen_app_contract::local_data::Record::decode(kind, self.bytes.as_deref().unwrap())
                .unwrap();
        assert_eq!(
            saved.intent,
            Some(intent),
            "service receives an action already durable with its draft"
        );
        self.resources.push(match request {
            gen_app_contract::telephony_request::Request::Dial { .. } => {
                gen_app_contract::Resource::Calls
            }
            gen_app_contract::telephony_request::Request::Sms { .. } => {
                gen_app_contract::Resource::MessagesSend
            }
        });
        Err(gen_app_contract::AppError::Denied)
    }
    fn telephony_intent_status(
        &mut self,
        _: gen_app_contract::telephony_request::IntentId,
    ) -> Result<Option<gen_app_contract::telephony_request::IntentStatus>, gen_app_contract::AppError>
    {
        Ok(None)
    }
    fn resource(
        &mut self,
        resource: gen_app_contract::Resource,
    ) -> Result<(), gen_app_contract::AppError> {
        self.resources.push(resource);
        Err(gen_app_contract::AppError::Denied)
    }
}
fn opened(effect: Option<Effect>, id: gen_app_contract::AppId) -> u64 {
    let Some(Effect::Task(gen_app_contract::tasks::TaskIntent::Open { app, request })) = effect
    else {
        panic!("expected an ordinary task open");
    };
    assert_eq!(app, id);
    request
}
fn fixture() -> (Shell, Box<UiState>) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    (shell, ui)
}
fn request(effect: Option<Effect>) -> u64 {
    match effect {
        Some(Effect::Communication(r)) => r.generation,
        _ => panic!("expected a typed refresh"),
    }
}
fn data() -> Projection {
    let mut p = Projection::EMPTY;
    p.available = true;
    for (i, c) in p.contacts.iter_mut().enumerate() {
        *c = Some(Contact {
            id: i as u64 + 1,
            name: Text::literal("Test"),
            number: Text::literal("012345"),
            favorite: false,
        });
    }
    p
}

fn data_for(ui: &UiState) -> Projection {
    let mut projection = data();
    let filter = match ui.communication_route() {
        Route::Messages => Some(gen_app_contract::communication::HistoryFilter::Messages),
        Route::Calls(CallsPage::History(filter)) => Some(
            gen_app_contract::communication::HistoryFilter::Calls(filter),
        ),
        _ => None,
    };
    if let Some(filter) = filter {
        projection.history = Some(gen_app_contract::communication::HistoryPage::empty(filter));
    }
    projection
}

#[test]
fn communication_catalogue_shortcuts_have_one_hub_and_return_to_the_library() {
    for hand in gen_desktop::Handedness::ALL {
        for tab in Tab::ALL {
            let (shell, mut ui) = fixture();
            ui.activate(Action::ReducedMotion, 0);
            ui.activate(Action::Handedness(hand), 0);
            ui.navigate(Screen::Applications, 100);
            frame(&mut ui, &shell, 400);
            let id = tab.application();
            let r = (0..ui.library_item_count())
                .filter_map(|i| ui.library_placement(i, 400))
                .find(|p| p.catalogue && p.item == gen_desktop::orbit::Item::App(id))
                .unwrap()
                .icon;
            ui.pointer(r.x + r.w / 2, r.y + r.h / 2, Phase::Down, &shell, 500);
            let effect = ui.pointer(r.x + r.w / 2, r.y + r.h / 2, Phase::Up, &shell, 520);
            assert_eq!(ui.modal(), Some(gen_ui::Modal::Communication));
            assert_eq!(ui.communication_route(), Route::root(tab));
            if tab == Tab::Calls {
                let task = opened(effect, id);
                assert!(ui.complete_application(id, task, Default::default(), 530));
                assert_eq!(
                    ui.presented_app().unwrap().mount,
                    gen_ui::AppMount::Communication(tab)
                );
            } else {
                assert!(ui.complete_communication(request(effect), data_for(&ui)));
            }
            frame(&mut ui, &shell, 900);
            let l = ui.launcher_layout(900);
            assert!(
                l.communication.y - (l.communication_title().y + l.communication_title().h) >= 16
            );
            assert_eq!(l.communication_contact(0).y, l.communication_draft().y);
            assert_eq!(l.communication_draft().y, l.communication_call_tab(0).y);
            ui.activate(Action::DismissCommunication, 1000);
            frame(&mut ui, &shell, 1300);
            assert_eq!(ui.screen(), Screen::Applications);
            assert_eq!(ui.modal(), None);
            assert!(ui.open_task_bounds(id, 1300).is_none());
            ui.lock_prompt(1400);
            assert_eq!(ui.activate(Action::Launch(id), 1500), None);
        }
    }
}

#[test]
fn title_and_body_follow_the_same_composition_without_crossing_clock_or_tabs() {
    for hand in gen_desktop::Handedness::ALL {
        for position in [0, 1024, 2048] {
            for p in (0..=1024).step_by(16) {
                let l = LauncherLayout::new(position, 0)
                    .with_handedness(hand)
                    .with_communication(p);
                assert!(l.communication_title().y >= l.clock.y + l.clock.h);
                assert_eq!(
                    l.communication_body().y + l.communication_content_offset(),
                    l.communication.y
                        + l.communication.h
                        + gen_ui::launcher_space::COMMUNICATION_CONTENT_GAP
                );
                assert!(l.open_tasks_home.y + l.open_tasks_home.h <= l.communication.y);
                if p == 1024 {
                    assert_eq!(l.communication_content_offset(), 0);
                }
            }
        }
    }
}

#[test]
fn message_compose_entry_stays_available_without_replacing_the_history() {
    let (shell, mut ui) = fixture();
    ui.activate(Action::ReducedMotion, 0);
    let generation = request(ui.activate(Action::Communication(Tab::Messages), 100));
    assert!(ui.complete_communication(generation, data_for(&ui)));
    frame(&mut ui, &shell, 500);
    let r = ui.launcher_layout(500).communication_draft();
    assert_eq!(layout::hit_at(&ui, &shell, r.x + 40, r.y + 70, 500), None);
    let generation = request(ui.activate(Action::Communication(Tab::Messages), 600));
    let mut projection = data_for(&ui);
    projection.draft = Text::literal("Draft fixture");
    assert!(ui.complete_communication(generation, projection));
    frame(&mut ui, &shell, 1000);
    assert_eq!(
        layout::hit_at(&ui, &shell, r.x + 40, r.y + 30, 1000),
        Some(Action::CommunicationRoute(Route::ComposeMessage))
    );
}

#[test]
fn calls_navigation_stays_pixel_stable_and_accepts_rapid_section_changes() {
    let (shell, mut ui) = fixture();
    let generation = request(ui.activate(
        Action::CommunicationRoute(Route::Calls(CallsPage::History(CallFilter::All))),
        100,
    ));
    assert!(ui.complete_communication(generation, data_for(&ui)));
    let mut memory = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut renderer = gen_ui::Renderer::new(&mut memory).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 600);
    let tab = ui.launcher_layout(600).communication_call_tab(0);
    let crop = |pixels: &[u32]| -> Vec<u32> {
        (tab.y..tab.y + tab.h)
            .flat_map(|y| {
                let start = y as usize * gen_ui::WIDTH + tab.x as usize;
                pixels[start..start + tab.w as usize].iter().copied()
            })
            .collect()
    };
    let baseline = crop(&pixels);
    for (now, page) in [
        (700, CallsPage::Voicemail),
        (740, CallsPage::History(CallFilter::Missed)),
        (780, CallsPage::Voicemail),
    ] {
        let target = ui
            .launcher_layout(now)
            .communication_call_tab(if page == CallsPage::Voicemail { 2 } else { 1 });
        assert!(matches!(
            layout::hit_at(&ui, &shell, target.x + 20, target.y + 20, now),
            Some(Action::CommunicationRoute(_))
        ));
        let generation = request(ui.activate(Action::CommunicationRoute(Route::Calls(page)), now));
        assert!(ui.complete_communication(generation, data_for(&ui)));
        for elapsed in [0, 10, 30] {
            renderer.render(&mut pixels, &mut ui, &shell, now + elapsed);
            assert_eq!(
                crop(&pixels),
                baseline,
                "the unchanged dialer tab must never slide, duplicate or fade"
            );
        }
    }
    renderer.render(&mut pixels, &mut ui, &shell, 1000);
    assert_eq!(ui.communication_route(), Route::Calls(CallsPage::Voicemail));
    assert_eq!(crop(&pixels), baseline);
}
fn frame(ui: &mut UiState, shell: &Shell, now: u64) {
    let mut commands = vec![gen_graphics::Command::EMPTY; gen_graphics::MAX_COMMANDS];
    let mut scene = gen_graphics::SceneFrame::new(&mut commands, now);
    gen_ui::gpu_scene::SceneRenderer::default().render(&mut scene, ui, shell, now, 4);
    assert!(scene.commands().is_ok());
    gen_ui::gpu_scene::SceneRenderer::submitted(ui, now);
}
fn folder(ui: &mut UiState) -> gen_desktop::orbit::FolderId {
    let mut desktop = gen_desktop::Desktop::new();
    let id = desktop
        .group_favorite(gen_app_contract::AppId::Notes, "Travail")
        .unwrap();
    let mut bytes = [0; gen_desktop::preferences::MAX_BYTES];
    let n = desktop.encode_preferences(&mut bytes, false, false);
    ui.restore_preferences(&bytes[..n]).unwrap();
    ui.navigate(Screen::Applications, 1000);
    ui.activate(Action::Folder(id), 1500);
    id
}
#[test]
fn native_owners_keep_the_composition_and_global_dismissal_returns_to_the_previous_view() {
    use gen_app_contract::scene::AppScene;
    use gen_ui::Modal;
    for source in [Screen::Home, Screen::Applications, Screen::Widgets] {
        for tab in [Tab::Contacts, Tab::Messages] {
            let (shell, mut ui) = fixture();
            if source == Screen::Applications {
                folder(&mut ui);
            } else {
                ui.navigate(source, 1000);
            }
            let parent_folder = ui.radial_level();
            frame(&mut ui, &shell, 1900);
            let generation = request(ui.activate(Action::Communication(tab), 2000));
            assert!(ui.complete_communication(generation, data_for(&ui)));
            frame(&mut ui, &shell, 2500);
            let route = Route::native(tab);
            let task = opened(
                ui.activate(Action::CommunicationRoute(route), 2600),
                tab.application(),
            );
            assert!(ui.complete_application(tab.application(), task, AppScene::default(), 2610));
            frame(&mut ui, &shell, 3100);
            assert_eq!(ui.modal(), Some(Modal::Communication));
            assert_eq!(
                ui.presented_app().unwrap().mount,
                gen_ui::AppMount::Communication(tab)
            );
            assert_eq!(ui.communication_route(), route);
            ui.close(3200);
            frame(&mut ui, &shell, 3700);
            assert_eq!(ui.communication_route(), Route::root(tab));
            assert!(ui.presented_app().is_none());
            assert!(matches!(
                ui.take_communication_request(),
                Some(Effect::Communication(_))
            ));
            ui.activate(Action::DismissCommunication, 3800);
            frame(&mut ui, &shell, 4300);
            assert_eq!(ui.modal(), None);
            assert_eq!(ui.screen(), source);
            assert_eq!(ui.radial_level(), parent_folder);
            ui.navigate(Screen::Home, 4350);
            opened(
                ui.activate(Action::ResumeTask(tab.application()), 4400),
                tab.application(),
            );
            assert_eq!(ui.modal(), Some(Modal::Communication));
            assert_eq!(ui.communication_route(), route);
            ui.activate(Action::DismissCommunication, 4800);
            frame(&mut ui, &shell, 5300);
            assert_eq!(
                ui.screen(),
                Screen::Home,
                "resuming the same native owner updates its return view"
            );
        }
    }
}
#[test]
fn contextual_search_returns_to_the_same_folder_after_an_application() {
    let (shell, mut ui) = fixture();
    let id = folder(&mut ui);
    frame(&mut ui, &shell, 1900);
    ui.open_search(2000);
    frame(&mut ui, &shell, 2500);
    ui.activate(Action::Launch(gen_app_contract::AppId::Settings), 2600);
    frame(&mut ui, &shell, 3000);
    ui.close(3100);
    frame(&mut ui, &shell, 3500);
    assert!(ui.search_active());
    ui.close(3600);
    frame(&mut ui, &shell, 4200);
    assert!(!ui.search_visible());
    assert_eq!(ui.screen(), Screen::Applications);
    assert_eq!(ui.radial_level(), Some(id));
}
#[test]
fn vertical_workspace_reflows_to_full_width_and_all_contacts_are_reachable() {
    let (shell, mut ui) = fixture();
    let generation = request(ui.activate(Action::Communication(Tab::Contacts), 1000));
    assert!(ui.complete_communication(generation, data_for(&ui)));
    let l = ui.launcher_layout(1600);
    assert_eq!(l.communication.w, gen_ui::WIDTH as i32 - 48);
    assert_eq!(l.communication.y, 170);
    for i in 0..8 {
        assert_eq!(
            layout::hit_at(&ui, &shell, 40 + (i % 2) * 222, 252 + (i / 2) * 108, 1600),
            Some(Action::CommunicationContact(i as u64 + 1))
        );
    }
    assert_eq!(
        layout::hit_at(
            &ui,
            &shell,
            l.communication_close.x + 24,
            l.communication_close.y + 24,
            1600
        ),
        Some(Action::DismissCommunication)
    );
}
#[test]
fn half_screen_vertical_pull_and_reversal_keep_the_visible_geometry() {
    let (shell, mut ui) = fixture();
    let l = ui.launcher_layout(1000);
    let x = l.communication.x + 24;
    let y = l.communication.y + 24;
    ui.pointer(x, y, Phase::Down, &shell, 1000);
    let generation = request(ui.pointer(x, y - 180, Phase::Move, &shell, 1100));
    let a = ui.launcher_layout(1100);
    assert!(a.communication.y < l.communication.y && a.communication.y > 158);
    assert!(ui.complete_communication(generation, data_for(&ui)));
    assert_eq!(
        ui.launcher_layout(1100),
        a,
        "async data cannot steal a pull"
    );
    ui.pointer(x, y - 100, Phase::Move, &shell, 1150);
    let b = ui.launcher_layout(1150);
    assert!(b.communication.y > a.communication.y);
    ui.pointer(x, y - 100, Phase::Cancel, &shell, 1200);
    assert_eq!(ui.launcher_layout(1200), b);
    ui.pointer(x, y, Phase::Down, &shell, 1800);
    assert_eq!(ui.modal(), None);
}
#[test]
fn contacts_follow_visible_positions_during_vertical_opening() {
    let (shell, mut ui) = fixture();
    let origin = ui.launcher_layout(1000).communication;
    let (x, y) = (origin.x + 24, origin.y + 24);
    ui.pointer(x, y, Phase::Down, &shell, 1000);
    let generation = request(ui.pointer(x, y - 180, Phase::Move, &shell, 1100));
    assert!(ui.complete_communication(generation, data_for(&ui)));
    let l = ui.launcher_layout(1100);
    let offset = l.communication_content_offset();
    assert!((100..450).contains(&offset));
    assert_eq!(layout::hit_at(&ui, &shell, 40, 252, 1100), None);
    assert_eq!(
        layout::hit_at(&ui, &shell, 40, 252 + offset, 1100),
        Some(Action::CommunicationContact(1))
    );
    assert_eq!(
        layout::hit_at(
            &ui,
            &shell,
            l.communication_close.x + 24,
            l.communication_close.y + 24,
            1100
        ),
        Some(Action::DismissCommunication)
    );
}
#[test]
fn header_pull_opens_controls_and_returns_to_communication() {
    let (shell, mut ui) = fixture();
    ui.navigate(Screen::Widgets, 1000);
    let generation = request(ui.activate(Action::Communication(Tab::Messages), 1500));
    assert!(ui.complete_communication(generation, data_for(&ui)));
    frame(&mut ui, &shell, 2000);
    ui.pointer(100, 30, Phase::Down, &shell, 2100);
    ui.pointer(100, 600, Phase::Move, &shell, 2300);
    ui.pointer(100, 600, Phase::Up, &shell, 2350);
    frame(&mut ui, &shell, 2800);
    assert_eq!(ui.modal(), Some(gen_ui::Modal::Controls));
    ui.close(2900);
    frame(&mut ui, &shell, 3400);
    assert_eq!(ui.modal(), Some(gen_ui::Modal::Communication));
    ui.close(3500);
    frame(&mut ui, &shell, 4000);
    assert_eq!(ui.screen(), Screen::Widgets);
    assert_eq!(ui.modal(), None);
}
#[test]
fn closed_locked_and_superseded_requests_cannot_publish_private_data() {
    let (_, mut ui) = fixture();
    let old = request(ui.activate(Action::Communication(Tab::Contacts), 1000));
    let latest = request(ui.activate(Action::Communication(Tab::Messages), 1400));
    assert!(!ui.complete_communication(old, data_for(&ui)));
    assert!(ui.complete_communication(latest, data_for(&ui)));
    assert!(!ui.complete_communication(latest, data_for(&ui)));
    ui.close(1800);
    assert!(!ui.complete_communication(latest, data_for(&ui)));
    let (_, mut closing) = fixture();
    let r = request(closing.activate(Action::Communication(Tab::Contacts), 1000));
    closing.close(1100);
    assert!(
        !closing.complete_communication(r, data_for(&closing)),
        "closing begins rejection immediately"
    );
    let (_, mut locked) = fixture();
    let r = request(locked.activate(Action::Communication(Tab::Contacts), 1000));
    locked.clear_private_view(1010);
    assert!(!locked.complete_communication(r, data_for(&locked)));
}

#[test]
fn switching_to_calls_cancels_a_contact_preparation_before_the_deferred_refresh() {
    use gen_app_contract::{
        AppId,
        communication::{ComposeTarget, ContactId, PreparedContact},
    };
    let (_, mut ui) = fixture();
    let generation = request(ui.activate(Action::Communication(Tab::Contacts), 1000));
    assert!(ui.complete_communication(generation, data_for(&ui)));
    let id = ContactId::new(3).unwrap();
    let generation = request(ui.activate(
        Action::CommunicationPrepare(id, ComposeTarget::Message),
        1500,
    ));
    opened(
        ui.activate(Action::Communication(Tab::Calls), 1600),
        AppId::Phone,
    );
    let mut resolved = data();
    resolved.prepared = Some(PreparedContact {
        id,
        target: ComposeTarget::Message,
        number: Text::literal("+3312345"),
    });
    assert!(
        !ui.complete_communication(generation, resolved),
        "leaving Contacts must cancel its pending navigation even before Calls refreshes"
    );
    assert!(matches!(
        ui.take_communication_request(),
        Some(Effect::Communication(_))
    ));
    assert_eq!(ui.presented_app().unwrap().id, AppId::Phone);
    assert!(ui.take_application_event().is_none());
}
#[test]
fn horizontal_spaces_and_vertical_workspace_share_proportional_geometry() {
    for position in [0, 512, 1024, 1536, 2048] {
        let origin = LauncherLayout::new(position, 0);
        for p in [0, 1, 256, 512, 1023, 1024] {
            let l = origin.with_communication(p);
            assert!(l.search.w >= 48);
            assert!(l.communication.w >= 48);
            assert!(l.clock.w > 0);
            if p == 0 {
                assert_eq!(l, origin);
            }
            if p == 1024 {
                assert_eq!(
                    l.communication,
                    LauncherLayout::new(1024, 0)
                        .with_communication(1024)
                        .communication
                );
            }
        }
    }
    let (shell, mut ui) = fixture();
    ui.navigate(Screen::Applications, 0);
    ui.pointer(200, 360, Phase::Down, &shell, 1000);
    ui.pointer(200, 220, Phase::Move, &shell, 1100);
    assert_eq!(
        ui.modal(),
        None,
        "application lists retain vertical scrolling"
    );
}

#[test]
fn calls_mount_the_real_phone_scene_and_keep_every_key_inside_the_shared_slot() {
    use gen_app_contract::{AppId, scene::AppEvent};
    use gen_builtin_apps::{Kind, handle};
    let (shell, mut ui) = fixture();
    let parent_folder = folder(&mut ui);
    frame(&mut ui, &shell, 1900);
    let request = opened(
        ui.activate(Action::Communication(Tab::Calls), 2000),
        AppId::Phone,
    );
    assert_eq!(ui.modal(), Some(gen_ui::Modal::Communication));
    assert_eq!(
        ui.presented_app().unwrap().mount,
        gen_ui::AppMount::Communication(Tab::Calls)
    );
    assert!(ui.application_visible());
    let mut store = PhoneStore::default();
    let mut scene = handle(Kind::Phone, AppEvent::Start, &mut store);
    assert!(ui.complete_application(AppId::Phone, request, scene, 2050));
    let content = ui.application_layout().content;
    assert_eq!(
        content,
        gen_ui::Rect::new(0, 278, 480, gen_ui::HEIGHT as i32 - 310)
    );
    for node in scene
        .nodes
        .iter()
        .flatten()
        .filter(|node| (10..=21).contains(&node.id))
    {
        let r = ui.application_layout().rect(node, 0);
        assert_eq!((r.w, r.h), (72, 72));
        assert_eq!(r.intersection(content), r);
        assert_eq!(
            layout::hit_at(&ui, &shell, r.x + 36, r.y + 36, 2600),
            Some(Action::AppEvent(AppId::Phone, AppEvent::Activate(node.id)))
        );
    }
    for (i, event) in [
        AppEvent::Activate(10),
        AppEvent::Activate(11),
        AppEvent::Activate(22),
        AppEvent::Activate(24),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            ui.activate(Action::AppEvent(AppId::Phone, event), 2700 + i as u64 * 100),
            Some(Effect::AppEvent(AppId::Phone, event))
        );
        scene = handle(Kind::Phone, event, &mut store);
        ui.show_application(AppId::Phone, scene, 2750 + i as u64 * 100);
    }
    assert!(
        scene
            .nodes
            .iter()
            .flatten()
            .any(|node| node.id == 1 && node.text.as_str() == "+1")
    );
    assert!(store.resources.is_empty());
    scene = handle(Kind::Phone, AppEvent::Activate(23), &mut store);
    assert!(
        scene
            .nodes
            .iter()
            .flatten()
            .any(|node| node.text.as_str() == "Accès refusé dans Confidentialité")
    );
    assert_eq!(store.resources, [gen_app_contract::Resource::Calls]);
    ui.show_application(AppId::Phone, scene, 3100);
    frame(&mut ui, &shell, 3400);
    ui.open(gen_ui::Modal::Controls, 3410);
    assert!(
        ui.application_visible(),
        "Controls must preserve the hosted Phone foreground lifecycle"
    );
    frame(&mut ui, &shell, 3800);
    ui.close(3900);
    frame(&mut ui, &shell, 4400);
    assert_eq!(ui.modal(), Some(gen_ui::Modal::Communication));
    ui.close(4500);
    frame(&mut ui, &shell, 5000);
    assert_eq!(ui.modal(), None);
    assert_eq!(ui.screen(), Screen::Applications);
    assert_eq!(ui.radial_level(), Some(parent_folder));
    assert_eq!(ui.open_task_count(), 1);
    ui.navigate(Screen::Home, 5050);
    let request = opened(
        ui.activate(Action::ResumeTask(AppId::Phone), 5100),
        AppId::Phone,
    );
    assert!(
        !matches!(
            ui.take_communication_request(),
            Some(Effect::Task(
                gen_app_contract::tasks::TaskIntent::Open { .. }
            ))
        ),
        "an explicit task resume must not also queue a second opening"
    );
    let scene = handle(Kind::Phone, AppEvent::Resume, &mut store);
    assert!(ui.complete_application(AppId::Phone, request, scene, 5150));
    assert_eq!(
        ui.presented_app().unwrap().mount,
        gen_ui::AppMount::Communication(Tab::Calls)
    );
    ui.close(5500);
    frame(&mut ui, &shell, 6000);
    assert_eq!(
        ui.modal(),
        None,
        "resume preserves the mount and captures its new source view"
    );
    assert_eq!(ui.screen(), Screen::Home);
    assert_eq!(ui.radial_level(), None);
}

#[test]
fn returning_from_settings_resumes_the_embedded_phone_once_before_reusing_it() {
    use gen_app_contract::{AppId, scene::AppScene, tasks::TaskIntent};
    use gen_desktop::catalog::Control;
    let (mut shell, mut ui) = fixture();
    let initial = opened(
        ui.activate(Action::Communication(Tab::Calls), 1000),
        AppId::Phone,
    );
    let instance = shell
        .trusted_applications_mut()
        .launch(AppId::Phone, 1)
        .unwrap();
    assert!(ui.complete_application(AppId::Phone, initial, AppScene::default(), 1100));
    frame(&mut ui, &shell, 1500);
    assert_eq!(shell.policy().foreground(), Some(instance.subject));
    ui.activate(Action::Control(Control::Settings), 1600);
    frame(&mut ui, &shell, 2100);
    assert_eq!(ui.screen(), Screen::Settings);
    assert!(!ui.application_visible());
    // This is the service's Work::Visibility(false) lifecycle operation.
    shell
        .trusted_applications_mut()
        .leave_foreground(2)
        .unwrap();
    assert_eq!(shell.policy().foreground(), None);
    ui.close(2200);
    frame(&mut ui, &shell, 2700);
    assert_eq!(ui.modal(), Some(gen_ui::Modal::Communication));
    assert_eq!(
        ui.presented_app().unwrap().mount,
        gen_ui::AppMount::Communication(Tab::Calls)
    );
    let resumed = opened(ui.take_communication_request(), AppId::Phone);
    assert_ne!(resumed, initial);
    // The typed open takes the normal StartOrResume path without a new instance.
    assert_eq!(
        shell
            .trusted_applications_mut()
            .resume(AppId::Phone, 3)
            .unwrap(),
        instance
    );
    assert!(ui.complete_application(AppId::Phone, resumed, AppScene::default(), 2750));
    assert_eq!(shell.policy().foreground(), Some(instance.subject));
    assert!(!matches!(
        ui.take_communication_request(),
        Some(Effect::Task(TaskIntent::Open { .. }))
    ));
    ui.open(gen_ui::Modal::Controls, 2800);
    frame(&mut ui, &shell, 3300);
    assert!(
        ui.application_visible(),
        "Controls preserves the task's foreground ownership"
    );
    ui.close(3400);
    frame(&mut ui, &shell, 3900);
    assert!(
        !matches!(
            ui.take_communication_request(),
            Some(Effect::Task(TaskIntent::Open { .. }))
        ),
        "returning from Controls must not open a second task request"
    );
    ui.fail_application(AppId::Phone, resumed, 4000);
    assert_eq!(
        ui.open_task_count(),
        1,
        "only Settings remains after Phone fails"
    );
    assert!(
        !matches!(
            ui.take_communication_request(),
            Some(Effect::Task(TaskIntent::Open { .. }))
        ),
        "an error never retries a task without user input"
    );
}

#[test]
fn contact_prefill_waits_for_the_matching_task_and_never_calls_or_sends() {
    use gen_app_contract::{
        AppId,
        communication::{ComposeTarget, ContactId, PreparedContact},
        scene::AppEvent,
    };
    for target in [ComposeTarget::Phone, ComposeTarget::Message] {
        let (shell, mut ui) = fixture();
        let generation = request(ui.activate(Action::Communication(Tab::Contacts), 1000));
        assert!(ui.complete_communication(generation, data_for(&ui)));
        frame(&mut ui, &shell, 1500);
        let id = ContactId::new(3).unwrap();
        let generation = request(ui.activate(Action::CommunicationPrepare(id, target), 1600));
        let mut resolved = data();
        resolved.prepared = Some(PreparedContact {
            id,
            target,
            number: Text::literal("+3312345"),
        });
        assert!(ui.complete_communication(generation, resolved));
        let app = target.application();
        let request = opened(ui.take_communication_request(), app);
        assert!(ui.take_application_event().is_none());
        let kind = if app == AppId::Phone {
            gen_builtin_apps::Kind::Phone
        } else {
            gen_builtin_apps::Kind::Messages
        };
        let mut store = PhoneStore::default();
        let scene = gen_builtin_apps::handle(kind, AppEvent::Start, &mut store);
        assert!(ui.complete_application(app, request, scene, 1700));
        let (id, event) = ui
            .take_application_event()
            .expect("prefill follows the admitted task");
        assert_eq!(id, app);
        assert_eq!(event, AppEvent::TextChanged(1, Text::literal("+3312345")));
        let scene = gen_builtin_apps::handle(kind, event, &mut store);
        assert!(
            scene
                .nodes
                .iter()
                .flatten()
                .any(|node| node.id == 1 && node.text.as_str() == "+3312345")
        );
        assert!(
            store.resources.is_empty(),
            "the service only prepares an editor"
        );
        assert!(ui.take_application_event().is_none());
    }
}

#[test]
fn embedded_phone_input_uses_the_native_number_filter_and_revokes_immediately() {
    use gen_app_contract::{AppId, scene::AppEvent};
    let (_, mut ui) = fixture();
    let request = opened(
        ui.activate(Action::Communication(Tab::Calls), 1000),
        AppId::Phone,
    );
    let scene = gen_builtin_apps::handle(
        gen_builtin_apps::Kind::Phone,
        AppEvent::Start,
        &mut PhoneStore::default(),
    );
    assert!(ui.complete_application(AppId::Phone, request, scene, 1010));
    ui.activate(Action::FocusApplication(1), 1500);
    assert!(ui.query_active());
    assert_eq!(
        ui.key(gen_hal::KeyCode::Character('7'), 1600),
        Some(Effect::AppEvent(
            AppId::Phone,
            AppEvent::TextChanged(1, Text::literal("7"))
        ))
    );
    assert_eq!(ui.key(gen_hal::KeyCode::Character('é'), 1650), None);
    ui.revoke_private_content(1700);
    assert!(!ui.query_active());
    assert!(ui.take_application_event().is_none());
    assert_eq!(ui.key(gen_hal::KeyCode::Character('1'), 1800), None);
}

#[test]
fn calls_opening_and_interrupted_reopening_keep_the_displayed_morph() {
    use gen_app_contract::{AppId, scene::AppEvent};
    let (shell, mut ui) = fixture();
    let old = opened(
        ui.activate(Action::Communication(Tab::Calls), 1000),
        AppId::Phone,
    );
    assert_eq!(ui.launcher_layout(1000).communication_progress, 0);
    let scene = gen_builtin_apps::handle(
        gen_builtin_apps::Kind::Phone,
        AppEvent::Start,
        &mut PhoneStore::default(),
    );
    assert!(ui.complete_application(AppId::Phone, old, scene, 1010));
    let opening = ui.launcher_layout(1120).communication_progress;
    assert!((1..1024).contains(&opening));
    ui.close(1120);
    assert_eq!(ui.launcher_layout(1120).communication_progress, opening);
    let closing = ui.launcher_layout(1180).communication_progress;
    let new = opened(
        ui.activate(Action::Communication(Tab::Calls), 1180),
        AppId::Phone,
    );
    assert_eq!(ui.launcher_layout(1180).communication_progress, closing);
    assert!(!ui.complete_application(AppId::Phone, old, scene, 1190));
    assert!(ui.complete_application(AppId::Phone, new, scene, 1190));
    frame(&mut ui, &shell, 1700);
    assert_eq!(ui.launcher_layout(1700).communication_progress, 1024);
}

#[test]
fn embedded_phone_bottom_exit_has_one_parent_for_fast_slow_and_cancelled_gestures() {
    use gen_app_contract::{AppId, scene::AppEvent};
    for duration in [80, 900] {
        for cancel in [false, true] {
            let (shell, mut ui) = fixture();
            let parent_folder = folder(&mut ui);
            let request = opened(
                ui.activate(Action::Communication(Tab::Calls), 2000),
                AppId::Phone,
            );
            let scene = gen_builtin_apps::handle(
                gen_builtin_apps::Kind::Phone,
                AppEvent::Start,
                &mut PhoneStore::default(),
            );
            assert!(ui.complete_application(AppId::Phone, request, scene, 2010));
            frame(&mut ui, &shell, 2600);
            // The system edge remains reachable while the native number editor
            // owns the keyboard. Capturing a gesture never activates a key.
            ui.activate(Action::FocusApplication(1), 2650);
            frame(&mut ui, &shell, 3000);
            let y = gen_ui::HEIGHT as i32 - 8;
            assert_eq!(ui.pointer(240, y, Phase::Down, &shell, 3100), None);
            assert_eq!(
                ui.pointer(240, y - 120, Phase::Move, &shell, 3100 + duration / 2),
                None
            );
            let pulled = ui
                .launcher_layout(3100 + duration / 2)
                .communication_progress;
            assert!((1..1024).contains(&pulled));
            assert_eq!(
                ui.pointer(
                    240,
                    y - 120,
                    if cancel { Phase::Cancel } else { Phase::Up },
                    &shell,
                    3100 + duration
                ),
                None
            );
            assert_eq!(
                ui.launcher_layout(3100 + duration).communication_progress,
                pulled
            );
            frame(&mut ui, &shell, 3600 + duration);
            if cancel {
                assert_eq!(ui.modal(), Some(gen_ui::Modal::Communication));
                assert_eq!(
                    ui.launcher_layout(3600 + duration).communication_progress,
                    1024
                );
                ui.activate(Action::FocusApplication(1), 3700 + duration);
                assert_eq!(
                    ui.key(gen_hal::KeyCode::Character('8'), 3800 + duration),
                    Some(Effect::AppEvent(
                        AppId::Phone,
                        AppEvent::TextChanged(1, Text::literal("8"))
                    ))
                );
                ui.activate(Action::DismissCommunication, 3900 + duration);
                frame(&mut ui, &shell, 4400 + duration);
            }
            assert_eq!(ui.modal(), None);
            assert_eq!(ui.screen(), Screen::Applications);
            assert_eq!(ui.radial_level(), Some(parent_folder));
            assert_eq!(ui.open_task_count(), 1);
        }
    }
}

#[test]
fn calls_sections_use_real_owner_only_for_dialing_and_preserve_its_draft() {
    use gen_app_contract::{AppId, scene::AppEvent};
    let (shell, mut ui) = fixture();
    let task = opened(
        ui.activate(Action::Communication(Tab::Calls), 1000),
        AppId::Phone,
    );
    let mut store = PhoneStore::default();
    let scene = gen_builtin_apps::handle(
        gen_builtin_apps::Kind::Phone,
        AppEvent::TextChanged(1, Text::literal("12345")),
        &mut store,
    );
    assert!(ui.complete_application(AppId::Phone, task, scene, 1010));
    frame(&mut ui, &shell, 1600);
    for (i, page) in [CallsPage::History(CallFilter::All), CallsPage::Voicemail]
        .into_iter()
        .enumerate()
    {
        let now = 1700 + i as u64 * 1000;
        let l = ui.launcher_layout(now);
        let tab = l.communication_call_tab(i + 1);
        assert_eq!(
            layout::hit_at(&ui, &shell, tab.x + tab.w / 2, tab.y + 20, now),
            Some(Action::CommunicationRoute(Route::Calls(page)))
        );
        let generation = request(ui.activate(Action::CommunicationRoute(Route::Calls(page)), now));
        assert!(ui.complete_communication(generation, data_for(&ui)));
        assert!(ui.presented_app().is_none());
        assert!(!ui.application_visible());
        assert_eq!(ui.open_task_count(), 1);
        frame(&mut ui, &shell, now + 500);
        if matches!(page, CallsPage::History(_)) {
            let filter = ui
                .launcher_layout(now + 500)
                .communication_history_filter(1);
            assert_eq!(
                layout::hit_at(&ui, &shell, filter.x + 24, filter.y + 20, now + 500),
                Some(Action::CommunicationRoute(Route::Calls(
                    CallsPage::History(CallFilter::Missed)
                )))
            );
        }
    }
    ui.close(3800);
    assert_eq!(ui.communication_route(), Route::Calls(CallsPage::Dialer));
    let task = opened(ui.take_communication_request(), AppId::Phone);
    let scene =
        gen_builtin_apps::handle(gen_builtin_apps::Kind::Phone, AppEvent::Resume, &mut store);
    assert!(
        scene
            .nodes
            .iter()
            .flatten()
            .any(|n| n.id == 1 && n.text.as_str() == "12345")
    );
    assert!(ui.complete_application(AppId::Phone, task, scene, 3810));
    assert!(
        store.resources.is_empty(),
        "view navigation never acquires Cellular"
    );
}

#[test]
fn native_contact_scroll_consumes_travel_before_small_samples_close_the_host() {
    use gen_app_contract::{AppId, local_data::Record, scene::AppEvent};
    let (shell, mut ui) = fixture();
    let task = opened(
        ui.activate(Action::CommunicationRoute(Route::ManageContacts), 1000),
        AppId::Contacts,
    );
    let mut record = Record::empty();
    for row in &mut record.contacts {
        *row = [Text::literal("Contact"), Text::literal("123")];
    }
    let mut bytes = [0; gen_app_contract::local_data::BYTES];
    let count = record
        .encode(gen_builtin_apps::Kind::Contacts as u8, &mut bytes)
        .unwrap();
    let mut store = PhoneStore {
        bytes: Some(bytes[..count].to_vec()),
        ..Default::default()
    };
    let scene = gen_builtin_apps::handle(
        gen_builtin_apps::Kind::Contacts,
        AppEvent::Start,
        &mut store,
    );
    let last_row = *scene.nodes.iter().flatten().find(|n| n.id == 47).unwrap();
    assert!(ui.complete_application(AppId::Contacts, task, scene, 1010));
    frame(&mut ui, &shell, 1600);
    assert!(
        ui.application_target(47, 1600).is_none(),
        "the host-owned back row leaves the last contact below the visible slot"
    );
    let before = ui.application_layout().rect(&last_row, 0).y;
    for (phase, y, now) in [
        (Phase::Down, 600, 1700),
        (Phase::Move, 500, 1750),
        (Phase::Up, 500, 1800),
    ] {
        assert_eq!(ui.pointer(240, y, phase, &shell, now), None);
    }
    frame(&mut ui, &shell, 2100);
    let after = ui.application_target(47, 2100).unwrap();
    assert_eq!(after.h, 56);
    assert!(after.y < before);
    assert_eq!(ui.launcher_layout(2100).communication_progress, 1024);
    ui.pointer(240, 420, Phase::Down, &shell, 2200);
    let scrolled = before - after.y;
    for (i, y) in [
        420 + scrolled / 3,
        420 + scrolled * 2 / 3,
        420 + scrolled + 8,
        420 + scrolled + 10,
        420 + scrolled + 14,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            ui.pointer(240, y, Phase::Move, &shell, 2250 + i as u64 * 20),
            None
        );
        assert_eq!(
            ui.launcher_layout(2250 + i as u64 * 20)
                .communication_progress,
            1024
        );
    }
    ui.pointer(240, 420 + scrolled + 26, Phase::Move, &shell, 2370);
    assert!(
        ui.launcher_layout(2370).communication_progress < 1024,
        "small residual reports accumulate only after the content reaches its upper edge"
    );
    ui.pointer(240, gen_ui::HEIGHT as i32 - 24, Phase::Move, &shell, 2420);
    ui.pointer(240, gen_ui::HEIGHT as i32 - 24, Phase::Up, &shell, 2460);
    assert!(
        ui.take_application_event().is_none(),
        "scrolling never activates a contact row"
    );
    frame(&mut ui, &shell, 3000);
    assert_eq!(ui.modal(), None);
    assert_eq!(ui.screen(), Screen::Home);
}

#[test]
fn host_owner_switch_and_late_scene_cannot_overwrite_the_current_native_editor() {
    use gen_app_contract::{AppId, scene::AppEvent};
    let (shell, mut ui) = fixture();
    let mut phone = PhoneStore::default();
    let phone_scene =
        gen_builtin_apps::handle(gen_builtin_apps::Kind::Phone, AppEvent::Start, &mut phone);
    let mut messages = PhoneStore::default();
    let message_scene = gen_builtin_apps::handle(
        gen_builtin_apps::Kind::Messages,
        AppEvent::TextChanged(2, Text::literal("Private draft")),
        &mut messages,
    );
    let first = opened(
        ui.activate(Action::CommunicationRoute(Route::ComposeMessage), 1000),
        AppId::Messages,
    );
    assert!(ui.complete_application(AppId::Messages, first, message_scene, 1010));
    let phone_request = opened(
        ui.activate(Action::Communication(Tab::Calls), 1600),
        AppId::Phone,
    );
    assert!(ui.complete_application(AppId::Phone, phone_request, phone_scene, 1610));
    let second = opened(
        ui.activate(Action::CommunicationRoute(Route::ComposeMessage), 2200),
        AppId::Messages,
    );
    assert!(!ui.complete_application(AppId::Messages, first, phone_scene, 2210));
    assert!(
        ui.complete_application(AppId::Phone, phone_request, phone_scene, 2220),
        "a background task can update its own retained scene"
    );
    frame(&mut ui, &shell, 2800);
    assert_eq!(ui.presented_app().unwrap().id, AppId::Messages);
    assert!(
        ui.application_target(2, 2800).is_some(),
        "the retained message editor belongs to Messages"
    );
    assert!(
        ui.application_target(10, 2800).is_none(),
        "Phone keys cannot be attributed to Messages"
    );
    assert!(ui.complete_application(AppId::Messages, second, message_scene, 2810));
    assert!(messages.resources.is_empty());
}

#[test]
fn communication_transition_commits_its_endpoint_and_returns_to_idle() {
    let (shell, mut ui) = fixture();
    let generation = request(ui.activate(
        Action::CommunicationRoute(Route::Calls(CallsPage::History(CallFilter::All))),
        100,
    ));
    assert!(ui.complete_communication(generation, data_for(&ui)));
    frame(&mut ui, &shell, 600);
    let generation = request(ui.activate(
        Action::CommunicationRoute(Route::Calls(CallsPage::Voicemail)),
        700,
    ));
    assert!(ui.complete_communication(generation, data_for(&ui)));
    let end = 700 + u64::from(ui.navigation_spec().duration_ms().min(220));
    frame(&mut ui, &shell, end - 1);
    assert!(
        ui.needs_frame(end),
        "commit the exact destination before the clock tick"
    );
    frame(&mut ui, &shell, end);
    assert!(
        !ui.needs_frame(end + 1),
        "a settled content transition must stay idle"
    );
}

#[test]
fn native_contact_transition_schedules_its_last_frame_before_the_next_clock_tick() {
    use gen_app_contract::{AppId, scene::AppEvent};
    let (shell, mut ui) = fixture();
    let task = opened(
        ui.activate(Action::CommunicationRoute(Route::ManageContacts), 1000),
        AppId::Contacts,
    );
    let mut store = PhoneStore::default();
    let list = gen_builtin_apps::handle(
        gen_builtin_apps::Kind::Contacts,
        AppEvent::Start,
        &mut store,
    );
    assert!(ui.complete_application(AppId::Contacts, task, list, 1010));
    frame(&mut ui, &shell, 1500);
    let editor = gen_builtin_apps::handle(
        gen_builtin_apps::Kind::Contacts,
        AppEvent::Activate(31),
        &mut store,
    );
    ui.show_application(AppId::Contacts, editor, 1600);
    let end = 1600 + u64::from(ui.navigation_spec().duration_ms());
    frame(&mut ui, &shell, end - 1);
    assert!(ui.application_target(1, end - 1).is_none());
    assert!(
        ui.needs_frame(end),
        "the native route must commit its exact endpoint"
    );
    frame(&mut ui, &shell, end);
    assert!(ui.application_target(1, end).is_some());
    assert!(
        !ui.needs_frame(end + 1),
        "a completed transition must return to idle"
    );
}

#[test]
fn native_contacts_back_unwinds_keyboard_edit_and_host_without_losing_the_draft() {
    use gen_app_contract::{AppId, scene::AppEvent};
    let (shell, mut ui) = fixture();
    let task = opened(
        ui.activate(Action::CommunicationRoute(Route::ManageContacts), 1000),
        AppId::Contacts,
    );
    let mut store = PhoneStore::default();
    let list = gen_builtin_apps::handle(
        gen_builtin_apps::Kind::Contacts,
        AppEvent::Start,
        &mut store,
    );
    assert!(ui.complete_application(AppId::Contacts, task, list, 1010));
    let editor = gen_builtin_apps::handle(
        gen_builtin_apps::Kind::Contacts,
        AppEvent::Activate(31),
        &mut store,
    );
    ui.show_application(AppId::Contacts, editor, 1600);
    let editor = gen_builtin_apps::handle(
        gen_builtin_apps::Kind::Contacts,
        AppEvent::TextChanged(1, Text::literal("Draft contact")),
        &mut store,
    );
    ui.show_application(AppId::Contacts, editor, 1650);
    frame(&mut ui, &shell, 2100);
    ui.activate(Action::FocusApplication(1), 2200);
    ui.close(2300);
    assert!(
        ui.take_application_event().is_none(),
        "first Back hides the keyboard"
    );
    frame(&mut ui, &shell, 2800);
    ui.pointer(8, 360, Phase::Down, &shell, 2900);
    ui.pointer(180, 360, Phase::Move, &shell, 2990);
    ui.pointer(180, 360, Phase::Up, &shell, 3000);
    assert_eq!(
        ui.take_application_event(),
        Some((AppId::Contacts, AppEvent::Back))
    );
    let list =
        gen_builtin_apps::handle(gen_builtin_apps::Kind::Contacts, AppEvent::Back, &mut store);
    ui.show_application(AppId::Contacts, list, 3010);
    frame(&mut ui, &shell, 3500);
    assert_eq!(ui.communication_route(), Route::ManageContacts);
    ui.close(3600);
    assert_eq!(ui.communication_route(), Route::Contacts);
    let editor = gen_builtin_apps::handle(
        gen_builtin_apps::Kind::Contacts,
        AppEvent::Activate(31),
        &mut store,
    );
    assert!(
        editor
            .nodes
            .iter()
            .flatten()
            .any(|n| n.id == 1 && n.text.as_str() == "Draft contact")
    );
    assert!(store.resources.is_empty());
}

#[test]
fn contextual_search_translates_native_controls_without_reflowing_the_dialpad() {
    use gen_app_contract::{AppId, scene::AppEvent};
    let (shell, mut ui) = fixture();
    let task = opened(
        ui.activate(Action::Communication(Tab::Calls), 1000),
        AppId::Phone,
    );
    let scene = gen_builtin_apps::handle(
        gen_builtin_apps::Kind::Phone,
        AppEvent::Start,
        &mut PhoneStore::default(),
    );
    assert!(ui.complete_application(AppId::Phone, task, scene, 1010));
    frame(&mut ui, &shell, 1600);
    let number = scene.nodes.iter().flatten().find(|n| n.id == 1).unwrap();
    let key = scene.nodes.iter().flatten().find(|n| n.id == 10).unwrap();
    let initial_number = ui.application_layout().rect(number, 0);
    let initial_key = ui.application_layout().rect(key, 0);
    ui.open_search(1700);
    for now in [1700, 1730, 1770, 1820, 2000] {
        frame(&mut ui, &shell, now);
        let inset = ui.launcher_layout(now).search_inset;
        let number = ui.application_layout().rect(number, 0);
        let key = ui.application_layout().rect(key, 0);
        assert_eq!(number.y - initial_number.y, inset);
        assert_eq!(key.y - initial_key.y, inset);
        assert_eq!((key.w, key.h), (72, 72));
        assert!(number.y + number.h <= key.y);
        assert!(
            ui.application_targets(now).next().is_none(),
            "search owns input while it is visible"
        );
    }
}

#[test]
fn contact_cards_and_actions_mirror_their_targets_without_mirroring_the_native_keypad() {
    use gen_app_contract::{
        AppId,
        communication::{ComposeTarget, ContactId},
        scene::AppEvent,
    };
    use gen_desktop::Handedness;
    let canonical = LauncherLayout::new(1024, 0).with_communication(1024);
    let mut keypads = [Vec::new(), Vec::new()];
    for (hand_index, hand) in Handedness::ALL.into_iter().enumerate() {
        let (shell, mut ui) = fixture();
        ui.activate(Action::Handedness(hand), 100);
        let generation = request(ui.activate(Action::Communication(Tab::Contacts), 1000));
        assert!(ui.complete_communication(generation, data_for(&ui)));
        frame(&mut ui, &shell, 1600);
        let l = ui.launcher_layout(1600);
        for index in 0..8 {
            let card = l.communication_contact(index);
            let favorite = l.communication_contact_favorite(index);
            let name = l.communication_contact_name(index);
            for (actual, right) in [
                (card, canonical.communication_contact(index)),
                (favorite, canonical.communication_contact_favorite(index)),
                (name, canonical.communication_contact_name(index)),
            ] {
                assert_eq!(actual, gen_ui::launcher_space::physical_rect(right, hand));
            }
            assert_eq!(favorite.intersection(card), favorite);
            assert_eq!(name.intersection(card), name);
            assert_eq!(name.intersection(favorite).w, 0);
            assert_eq!(
                layout::hit_at(&ui, &shell, card.x + card.w / 2, card.y + 72, 1600),
                Some(Action::CommunicationContact(index as u64 + 1))
            );
            assert_eq!(
                layout::hit_at(&ui, &shell, favorite.x + 24, favorite.y + 24, 1600),
                Some(Action::CommunicationFavorite(index as u64 + 1, true))
            );
        }
        ui.activate(Action::CommunicationContact(3), 1700);
        frame(&mut ui, &shell, 2200);
        let l = ui.launcher_layout(2200);
        for (index, action) in [
            Action::Communication(Tab::Contacts),
            Action::CommunicationFavorite(3, true),
            Action::CommunicationPrepare(ContactId::new(3).unwrap(), ComposeTarget::Phone),
            Action::CommunicationPrepare(ContactId::new(3).unwrap(), ComposeTarget::Message),
        ]
        .into_iter()
        .enumerate()
        {
            let target = l.communication_contact_action(index);
            assert_eq!(
                target,
                gen_ui::launcher_space::physical_rect(
                    canonical.communication_contact_action(index),
                    hand
                )
            );
            assert_eq!(
                layout::hit_at(&ui, &shell, target.x + 24, target.y + 24, 2200),
                Some(action)
            );
        }
        let task = opened(
            ui.activate(Action::Communication(Tab::Calls), 2300),
            AppId::Phone,
        );
        let scene = gen_builtin_apps::handle(
            gen_builtin_apps::Kind::Phone,
            AppEvent::Start,
            &mut PhoneStore::default(),
        );
        assert!(ui.complete_application(AppId::Phone, task, scene, 2310));
        frame(&mut ui, &shell, 2800);
        keypads[hand_index] = (10..=21)
            .map(|id| ui.application_target(id, 2800).unwrap())
            .collect();
    }
    assert_eq!(
        keypads[0], keypads[1],
        "hand preference moves shell actions, never native dial symbols"
    );
}
