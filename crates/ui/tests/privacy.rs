use gen_app_contract::{AppId, AppManifest, Permissions, Text};
use gen_hal::KeyCode;
use gen_policy::{Mode, Resource};
use gen_shell::Shell;
use gen_ui::{Action, Effect, Modal, Phase, PrivacyPage, Screen, UiState, layout};

fn install(shell: &mut Shell, value: u8, name: &str, permissions: Permissions) -> AppId {
    let id = AppId([value; 32]);
    let now = 1;
    shell
        .trusted_applications_mut()
        .activate_verified(
            id,
            [7; 32],
            AppManifest {
                target: None,
                bundle: Text::new(&format!("test.app{value}")).unwrap(),
                name: Text::new(name).unwrap(),
                description: Text::literal("Fixture"),
                version: 1,
                abi: 4,
                data_schema: 1,
                icon_color: 0xabcdef,
                permissions,
                fields: [None; gen_app_contract::FIELD_CAPACITY],
                integration: None,
            },
            [value; 32],
            now,
        )
        .unwrap();
    id
}
fn shell() -> Shell {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    shell
}
fn tap(ui: &mut UiState, shell: &Shell, x: i32, y: i32, at: u64) -> Option<Effect> {
    ui.pointer(x, y, Phase::Down, shell, at);
    ui.pointer(x, y, Phase::Up, shell, at + 20)
}
fn swipe(ui: &mut UiState, shell: &Shell, at: u64) {
    ui.pointer(230, 630, Phase::Down, shell, at);
    ui.pointer(230, 450, Phase::Move, shell, at + 50);
    assert_eq!(ui.pointer(230, 305, Phase::Up, shell, at + 120), None);
}

#[test]
fn installed_apps_use_stable_identity_and_only_declared_permissions() {
    let mut shell = shell();
    let id = install(
        &mut shell,
        21,
        "Aaa Recorder",
        Permissions::NONE.with(Resource::Microphone),
    );
    let foreground = shell.policy().foreground();
    let selection = shell.app();
    let events = shell.policy().audit().len();
    let mut ui = UiState::new();
    ui.navigate(Screen::Privacy, 0);
    ui.sync_applications(&shell);
    assert_eq!(tap(&mut ui, &shell, 200, 308, 400), None);
    assert_eq!(ui.privacy_page(), PrivacyPage::Application(id));
    assert_eq!(tap(&mut ui, &shell, 200, 308, 800), None);
    assert_eq!(
        ui.privacy_page(),
        PrivacyPage::Permission(id, Resource::Microphone)
    );
    assert_eq!(
        tap(&mut ui, &shell, 200, 496, 1200),
        Some(Effect::AppRule {
            id,
            resource: Resource::Microphone,
            mode: Mode::Foreground,
            seconds: 60,
        })
    );
    ui.activate(Action::InspectPermission(id, Resource::Contacts), 1600);
    assert_eq!(
        ui.privacy_page(),
        PrivacyPage::Permission(id, Resource::Microphone)
    );
    assert_eq!(
        ui.activate(
            Action::AppRule {
                id,
                resource: Resource::Contacts,
                mode: Mode::Always,
                seconds: 0
            },
            1900
        ),
        None
    );
    assert_eq!(shell.policy().foreground(), foreground);
    assert_eq!(shell.app(), selection);
    assert_eq!(
        shell.policy().audit().len(),
        events,
        "browsing and intents cannot mutate authoritative policy"
    );
}

#[test]
fn inertial_lists_preserve_position_and_never_turn_a_drag_into_a_grant() {
    let mut shell = shell();
    for i in 20..45 {
        install(&mut shell, i, &format!("Custom {i}"), Permissions::ALL);
    }
    let mut ui = UiState::new();
    ui.navigate(Screen::Privacy, 0);
    ui.sync_applications(&shell);
    swipe(&mut ui, &shell, 400);
    let root_offset = ui.privacy_scroll_offset();
    assert!(root_offset > 0);
    assert_eq!(ui.privacy_page(), PrivacyPage::Applications);
    ui.activate(Action::InspectApp(AppId::Notes), 1000);
    swipe(&mut ui, &shell, 1400);
    let detail_offset = ui.privacy_scroll_offset();
    assert!(detail_offset > 0);
    ui.activate(
        Action::InspectPermission(AppId::Notes, Resource::FilesWrite),
        1800,
    );
    ui.close(2200);
    assert_eq!(ui.privacy_page(), PrivacyPage::Application(AppId::Notes));
    assert_eq!(ui.privacy_scroll_offset(), detail_offset);
    ui.close(2600);
    assert_eq!(ui.privacy_page(), PrivacyPage::Applications);
    assert_eq!(ui.privacy_scroll_offset(), root_offset);
}

#[test]
fn registry_changes_cancel_captured_targets_and_removed_apps_cannot_receive_a_grant() {
    let mut shell = shell();
    let id = install(&mut shell, 21, "Aaa Recorder", Permissions::ALL);
    let mut ui = UiState::new();
    ui.navigate(Screen::Privacy, 0);
    ui.sync_applications(&shell);
    ui.pointer(200, 308, Phase::Down, &shell, 400);
    shell.trusted_applications_mut().uninstall(id, 1).unwrap();
    assert_eq!(ui.pointer(200, 308, Phase::Up, &shell, 450), None);
    assert_eq!(ui.privacy_page(), PrivacyPage::Applications);
    let id = install(&mut shell, 22, "Aaa Camera", Permissions::ALL);
    ui.sync_applications(&shell);
    ui.activate(Action::InspectPermission(id, Resource::CameraRear), 800);
    shell.trusted_applications_mut().uninstall(id, 1).unwrap();
    ui.sync_applications(&shell);
    assert_eq!(ui.privacy_page(), PrivacyPage::Applications);
    assert_eq!(ui.key(KeyCode::Three, 1200), None);
    assert_eq!(
        ui.activate(
            Action::AppRule {
                id,
                resource: Resource::CameraRear,
                mode: Mode::Always,
                seconds: 0
            },
            1200
        ),
        None
    );
}

#[test]
fn system_switches_are_separate_and_back_restores_the_entry_point() {
    let shell = shell();
    let mut ui = UiState::new();
    ui.navigate(Screen::Settings, 0);
    ui.navigate(Screen::Privacy, 300);
    ui.sync_applications(&shell);
    assert_eq!(tap(&mut ui, &shell, 200, 190, 700), None);
    assert_eq!(ui.privacy_page(), PrivacyPage::System);
    assert_eq!(
        tap(&mut ui, &shell, 200, 308, 1100),
        Some(Effect::Kill {
            resource: Resource::LocationApproximate,
            enabled: true
        })
    );
    ui.close(1400);
    assert_eq!(ui.privacy_page(), PrivacyPage::Applications);
    ui.close(1700);
    assert_eq!(ui.screen(), Screen::Settings);
    ui.open(Modal::InstalledApps, 2000);
    ui.activate(Action::InspectApp(AppId::Camera), 2400);
    ui.close(2800);
    ui.close(3200);
    assert_eq!(ui.screen(), Screen::Settings);
    assert_eq!(ui.modal(), Some(Modal::InstalledApps));
}

#[test]
fn clipped_rows_and_empty_system_apps_have_no_hidden_permission_controls() {
    let shell = shell();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::InspectApp(AppId::Settings), 0);
    assert_eq!(tap(&mut ui, &shell, 200, 308, 400), None);
    assert_eq!(ui.privacy_page(), PrivacyPage::Application(AppId::Settings));
    assert_eq!(ui.key(KeyCode::One, 500), None);
    ui.activate(Action::InspectApp(AppId::Atlas), 800);
    swipe(&mut ui, &shell, 1200);
    let y = layout::privacy::viewport(&ui).y - 5;
    assert_eq!(tap(&mut ui, &shell, 200, y, 1700), None);
    assert_eq!(ui.privacy_page(), PrivacyPage::Application(AppId::Atlas));
}

#[test]
fn a_visible_notice_cannot_toggle_the_system_rule_underneath() {
    let shell = shell();
    let mut ui = UiState::new();
    ui.navigate(Screen::Privacy, 0);
    ui.sync_applications(&shell);
    ui.activate(Action::PrivacySystem, 400);
    ui.notify("État actualisé.", 800);
    let area = layout::notice(&ui, 800).unwrap();
    let x = area.x + 200;
    let y = area.y + 12;
    assert!(matches!(
        layout::hit(&ui, &shell, x, y),
        Some(Action::Kill { .. })
    ));
    assert_eq!(tap(&mut ui, &shell, x, y, 1000), None);
    assert!(matches!(
        tap(&mut ui, &shell, x, y, 4000),
        Some(Effect::Kill { .. })
    ));
}
