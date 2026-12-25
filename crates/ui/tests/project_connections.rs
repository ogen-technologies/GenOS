#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_app_contract::{
    AppError, AppId, AppInstanceId, AppManifest, ExecutableTarget, PROJECT_ABI_VERSION,
    Permissions, Subject, Text, project_connections as model,
    project_credentials::{Kind, Request as Credential, Scope},
    project_review::Transport,
};
use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_ui::{
    Action, CACHE_PIXELS, Effect, Modal, PIXELS, Phase, PrivacyPage,
    ProjectConnectionControl as Control, Renderer, UiState, layout,
};

const APP: AppId = AppId([0x73; 32]);
const ARTIFACT: [u8; 32] = [0x42; 32];
fn install(shell: &mut Shell, artifact: [u8; 32], version: u64) {
    shell
        .trusted_applications_mut()
        .activate_verified(
            APP,
            [7; 32],
            AppManifest {
                target: Some(ExecutableTarget::LEGACY),
                bundle: Text::literal("test.connections"),
                name: Text::literal("Maison connectée"),
                description: Text::literal("UI fixture only"),
                version,
                abi: PROJECT_ABI_VERSION,
                data_schema: 1,
                icon_color: 0xabcdef,
                permissions: Permissions::NONE.with(gen_policy::Resource::Internet),
                fields: [None; gen_app_contract::FIELD_CAPACITY],
                integration: None,
            },
            artifact,
            1,
        )
        .unwrap();
}
fn fixture() -> (Shell, Box<UiState>) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    install(&mut shell, ARTIFACT, 1);
    let mut ui = Box::new(UiState::new());
    ui.set_secure_storage(true);
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    (shell, ui)
}
fn open(ui: &mut UiState, now: u64) -> model::Request {
    let Some(Effect::ProjectConnections(r)) =
        ui.activate(Action::ProjectConnections(Control::Open(APP)), now)
    else {
        panic!("missing installed connection request")
    };
    assert_eq!(r.command, model::Command::List { page: 0 });
    assert_eq!(r.epoch, 0);
    r
}
fn entry(connection: u32) -> model::Entry {
    model::Entry {
        connection,
        name: Text::literal("Service principal"),
        host: Text::literal("api.example.invalid"),
        port: 443,
        transport: Transport::Http,
        tls: true,
        requires_credential: true,
        credential: Some(Kind::Bearer),
    }
}
fn page(request: model::Request, two_pages: bool) -> model::Projection {
    let mut p = model::Projection {
        request,
        service_epoch: 71,
        version: 1,
        page_count: if two_pages { 2 } else { 1 },
        items: [None; model::PAGE],
        error: None,
    };
    for (i, s) in p.items.iter_mut().enumerate() {
        *s = Some(entry(i as u32 + 1));
    }
    p
}
fn credential(connection: u32, token: u64) -> Credential {
    Credential {
        token,
        scope: Scope {
            application: APP,
            instance: AppInstanceId {
                subject: Subject::new(6, 1).unwrap(),
                generation: 4,
            },
            epoch: 71,
            project: [0x81; 32],
            revision: 3,
            connection,
            slot: 7,
        },
        kind: Kind::Bearer,
        host: Text::literal("api.example.invalid"),
        port: 443,
        transport: Transport::Http,
        stored_revision: 0,
    }
}
#[test]
fn exact_metadata_pages_do_not_launch_an_application_or_inherit_old_replies() {
    let (shell, mut ui) = fixture();
    let foreground = shell.policy().foreground();
    let selected = shell.app();
    ui.activate(Action::InspectApp(APP), 1000);
    let row = layout::privacy::row(0, 0);
    ui.pointer(row.x + 100, row.y + 36, Phase::Down, &shell, 1400);
    let Some(Effect::ProjectConnections(request)) =
        ui.pointer(row.x + 100, row.y + 36, Phase::Up, &shell, 1420)
    else {
        panic!("app details must expose its connection row")
    };
    assert_eq!(request.epoch, 0);
    assert_eq!(ui.privacy_page(), PrivacyPage::Connections(APP));
    let mut wrong = page(request, true);
    wrong.request.id += 1;
    assert!(!ui.apply_project_connections(wrong));
    let mut wrong = page(request, true);
    wrong.request.artifact = [9; 32];
    assert!(!ui.apply_project_connections(wrong));
    let mut wrong = page(request, true);
    wrong.version = 2;
    assert!(!ui.apply_project_connections(wrong));
    let first = page(request, true);
    assert!(ui.apply_project_connections(first.clone()));
    let Some(Effect::ProjectConnections(next)) =
        ui.activate(Action::ProjectConnections(Control::Next), 1800)
    else {
        panic!("next page")
    };
    assert_eq!(next.epoch, 71);
    assert!(next.id > request.id);
    assert_eq!(next.command, model::Command::List { page: 1 });
    assert_eq!(
        ui.project_connections(),
        Some(&first),
        "the current content remains while loading"
    );
    assert!(!ui.apply_project_connections(first));
    assert!(ui.apply_project_connections(model::Projection::failure(next, AppError::Busy)));
    assert_eq!(ui.project_connections().unwrap().items[0], Some(entry(1)));
    let Some(Effect::ProjectConnections(refresh)) =
        ui.activate(Action::ProjectConnections(Control::Refresh), 2000)
    else {
        panic!("refresh must recover the supervisor epoch")
    };
    assert_eq!(refresh.epoch, 0);
    let mut renewed = page(refresh, false);
    renewed.service_epoch = 72;
    assert!(ui.apply_project_connections(renewed));
    let Some(Effect::ProjectConnections(configure)) =
        ui.activate(Action::ProjectConnections(Control::Configure(1)), 2100)
    else {
        panic!("configure after epoch discovery")
    };
    assert_eq!(configure.epoch, 72);

    assert_eq!(shell.policy().foreground(), foreground);
    assert_eq!(shell.app(), selected);
}
#[test]
fn closed_installed_app_uses_one_exact_protected_prompt_without_a_fake_window() {
    let (_shell, mut ui) = fixture();
    let request = open(&mut ui, 1000);
    assert!(!ui.show_project_credentials(credential(1, 1), 1001));
    let mut p = page(request, false);
    p.items[1] = Some(model::Entry {
        connection: 2,
        tls: false,
        credential: None,
        ..entry(2)
    });
    assert!(ui.apply_project_connections(p));
    assert!(
        ui.activate(Action::ProjectConnections(Control::Configure(2)), 1100)
            .is_none()
    );
    assert!(
        ui.activate(Action::ProjectConnections(Control::Configure(44)), 1100)
            .is_none()
    );
    let Some(Effect::ProjectConnections(configure)) =
        ui.activate(Action::ProjectConnections(Control::Configure(1)), 1100)
    else {
        panic!("configure exact listed connection")
    };
    assert_eq!(
        configure.command,
        model::Command::Configure { connection: 1 }
    );
    assert_eq!(configure.epoch, 71);
    assert!(!ui.show_project_credentials(credential(3, 1), 1101));
    assert!(
        ui.show_project_credentials(credential(1, 1), 1102),
        "Settings admits its exact Background instance without a foreground task"
    );
    assert!(ui.project_credentials().is_some());
    assert!(!ui.show_project_credentials(credential(3, 2), 1103));
    assert!(ui.finish_project_credentials(1, 71, 1104));
    assert!(
        !ui.show_project_credentials(credential(1, 2), 1105),
        "finishing consumes the expected prompt, even with a newer token"
    );
    let Some(Effect::ProjectConnections(next)) =
        ui.activate(Action::ProjectConnections(Control::Configure(1)), 1106)
    else {
        panic!("explicit new request")
    };
    assert!(next.id > configure.id);
}
#[test]
fn back_registry_change_and_lock_retire_the_pending_selection() {
    let (mut shell, mut ui) = fixture();
    let old = open(&mut ui, 1000);
    ui.close(1400);
    assert_eq!(ui.privacy_page(), PrivacyPage::Application(APP));
    assert!(!ui.apply_project_connections(page(old, false)));
    let request = open(&mut ui, 1800);
    assert!(request.id > old.id);
    install(&mut shell, [8; 32], 2);
    ui.sync_applications(&shell);
    assert!(ui.project_connections().is_none());
    assert!(!ui.apply_project_connections(page(request, false)));
    let request = open(&mut ui, 2200);
    ui.revoke_private_content(2300);
    assert!(ui.project_connections().is_none());
    assert!(!ui.apply_project_connections(page(request, false)));
    assert!(!ui.show_project_credentials(credential(1, 1), 2301));
}
#[test]
fn removal_has_two_explicit_choices_bound_to_the_exact_installed_artifact() {
    for hand in gen_desktop::Handedness::ALL {
        let (shell, mut ui) = fixture();
        ui.activate(Action::Handedness(hand), 0);
        assert!(
            ui.activate(Action::Uninstall(APP), 100).is_none(),
            "legacy removal cannot bypass the data choice"
        );
        assert!(
            ui.activate(Action::UninstallProject(APP, true), 100)
                .is_none()
        );
        ui.activate(Action::InspectApp(APP), 1000);
        ui.activate(Action::Open(Modal::ConfirmUninstall(APP)), 1400);
        let geometry =
            layout::store::StoreLayout::new(gen_ui::WIDTH as i32, gen_ui::HEIGHT as i32, hand);
        let a = geometry.project_remove_choice(false);
        let b = geometry.project_remove_choice(true);
        assert!(a.y + a.h < b.y);
        assert!(b.y + b.h <= geometry.panel.y + geometry.panel.h);
        assert_eq!(
            geometry.close,
            layout::navigation::back(
                gen_ui::Rect::new(
                    geometry.panel.x + 16,
                    geometry.panel.y + 16,
                    geometry.panel.w - 32,
                    44
                ),
                hand
            )
        );
        for erase in [false, true] {
            let r = geometry.project_remove_choice(erase);
            ui.pointer(r.x + r.w / 2, r.y + r.h / 2, Phase::Down, &shell, 1800);
            assert_eq!(
                ui.pointer(r.x + r.w / 2, r.y + r.h / 2, Phase::Up, &shell, 1820),
                Some(Effect::UninstallProject {
                    id: APP,
                    artifact: ARTIFACT,
                    registry_revision: shell.applications().revision(),
                    erase_data: erase
                })
            );
        }
    }
}
#[test]
fn retained_connection_pages_and_scrolling_paint_without_allocations() {
    for hand in gen_desktop::Handedness::ALL {
        let (shell, mut ui) = fixture();
        ui.activate(Action::Handedness(hand), 0);
        let r = open(&mut ui, 1000);
        assert!(ui.apply_project_connections(page(r, true)));
        let mut scratch = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
        let mut cpu = Renderer::new(&mut scratch).unwrap();
        let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
        cpu.render(&mut pixels, &mut ui, &shell, 1400);
        let (_, counts) = allocations::measure(|| {
            ui.pointer(layout::privacy::x(220), 620, Phase::Down, &shell, 1500);
            ui.pointer(layout::privacy::x(220), 410, Phase::Move, &shell, 1550);
            ui.pointer(layout::privacy::x(220), 330, Phase::Up, &shell, 1600);
            for now in [1700, 1800, 2000] {
                cpu.render(&mut pixels, &mut ui, &shell, now);
                let mut frame = SceneFrame::new(&mut arena, now);
                gpu.prepare(&mut frame, &mut ui, &shell, now, 4)
                    .unwrap()
                    .commit(&mut gpu, &mut ui);
            }
        });
        assert_eq!(counts, allocations::Counts::default());
        assert!(ui.privacy_scroll_offset() > 0);
    }
}
