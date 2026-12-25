use gen_app_contract::{
    AppId, Text,
    scene::{AppEvent, AppScene, Node, NodeKind},
};
use gen_hal::KeyCode;
use gen_ui::{Action, Effect, Modal, Screen, UiState};
#[test]
fn native_text_focus_is_scoped_and_disappears_on_lock_or_navigation() {
    let id = AppId([17; 32]);
    let mut scene = AppScene::default();
    scene.nodes[0] = Some(Node {
        id: 1,
        kind: NodeKind::TextInput,
        x: 24,
        y: 300,
        width: 432,
        height: 60,
        text: Text::literal("Bonjour"),
        value: 0,
    });
    let mut ui = UiState::new();
    ui.open(Modal::Application(id), 0);
    ui.show_application(id, scene, 0);
    assert!(ui.key(KeyCode::Character('a'), 500).is_none());
    ui.activate(Action::FocusApplication(1), 500);
    assert_eq!(
        ui.key(KeyCode::Character('a'), 1000),
        Some(Effect::AppEvent(
            id,
            AppEvent::TextChanged(1, Text::literal("Bonjoura"))
        ))
    );
    ui.navigate(Screen::Home, 1100);
    assert!(!ui.query_active());
    assert!(ui.take_application_event().is_none());
    ui.open(Modal::Application(AppId([18; 32])), 1400);
    ui.show_application(AppId([18; 32]), scene, 1400);
    assert!(ui.key(KeyCode::Character('a'), 2000).is_none());
    ui.activate(Action::FocusApplication(1), 2000);
    ui.clear_private_view(2100);
    assert!(!ui.query_active());
    assert!(ui.key(KeyCode::Character('a'), 2300).is_none());
}

#[test]
fn revocation_discards_private_input_without_closing_administrative_controls() {
    let mut ui = UiState::new();
    ui.open_search(0);
    ui.key(KeyCode::Character('s'), 500);
    assert_eq!(ui.query().as_str(), "s");
    ui.open(Modal::Controls, 600);
    ui.revoke_private_content(900);
    assert_eq!(ui.modal(), Some(Modal::Controls));
    assert_eq!(ui.query().as_str(), "");
    assert!(ui.take_application_event().is_none());

    ui.open(Modal::Application(AppId([17; 32])), 1000);
    ui.show_application(AppId([17; 32]), AppScene::default(), 1000);
    ui.revoke_private_content(1500);
    assert_eq!(ui.screen(), Screen::Home);
    assert_eq!(ui.modal(), None);
    assert!(!ui.query_active());
}
