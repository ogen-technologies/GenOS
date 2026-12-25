use gen_app_contract::{AppId, Permissions, Resource, Text, actions::*};
use gen_shell::Shell;
use gen_ui::{Action, Effect, Modal, Phase, UiState};
fn review() -> ReviewView {
    ReviewView {
        id: 42,
        caller: AppId::Notes,
        caller_name: Text::literal("Notes"),
        descriptor: Descriptor {
            target: AppId::Camera,
            application: Text::literal("Caméra"),
            action: 1,
            key: Text::literal("photo"),
            title: Text::literal("Photographier"),
            parameters: [None; 3],
            permissions: Permissions::NONE.with(Resource::CameraRear),
            account_required: false,
            assistant_allowed: false,
            result: None,
        },
        invocation: Invocation::new(1, [None; 3]).unwrap(),
        remembered: false,
    }
}
fn tap(ui: &mut UiState, shell: &Shell, x: i32, y: i32, now: u64) -> Option<Effect> {
    assert!(ui.pointer(x, y, Phase::Down, shell, now).is_none());
    ui.pointer(x, y, Phase::Up, shell, now + 10)
}
#[test]
fn trusted_consent_keeps_caller_visible_blocks_underlying_taps_and_confirms_once() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.open(Modal::Application(AppId::Notes), 0);
    ui.action_review(Some(review()), 500);
    assert_eq!(ui.modal(), Some(Modal::Application(AppId::Notes)));
    assert_eq!(tap(&mut ui, &shell, 434, 90, 800), None); // app close button is covered
    assert_eq!(ui.modal(), Some(Modal::Application(AppId::Notes)));
    assert_eq!(tap(&mut ui, &shell, 240, 572, 900), None);
    assert_eq!(
        tap(&mut ui, &shell, 368, 638, 1000),
        Some(Effect::Action(Command::Confirm {
            request: 42,
            remember: true
        }))
    );
    assert_eq!(tap(&mut ui, &shell, 368, 638, 1100), None);
    assert_eq!(ui.key(gen_hal::KeyCode::Escape, 1150), None);
    ui.action_review(None, 1200);
    assert_eq!(ui.modal(), Some(Modal::Application(AppId::Notes)));
    assert_eq!(ui.take_application_event(), None);
}
#[test]
fn cancellation_revocation_and_lock_never_reuse_a_pending_consent() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.open(Modal::Application(AppId::Notes), 0);
    ui.action_review(Some(review()), 500);
    assert_eq!(
        tap(&mut ui, &shell, 112, 638, 800),
        Some(Effect::Action(Command::Cancel(42)))
    );
    let grant = GrantSummary {
        caller: AppId::Notes,
        target: AppId::Camera,
        action: 1,
    };
    ui.set_action_grants(&[grant]);
    ui.activate(Action::Integrations(AppId::Notes), 900);
    assert_eq!(
        tap(&mut ui, &shell, 408, 238, 1000),
        Some(Effect::Action(Command::Revoke(grant)))
    );
    assert_eq!(tap(&mut ui, &shell, 408, 238, 1100), None);
    ui.revoke_action_content(1150);
    ui.set_action_grants(&[]);
    assert_eq!(tap(&mut ui, &shell, 408, 238, 1190), None);
    ui.clear_private_view(1200);
    ui.open(Modal::Unlock, 1200);
    assert_eq!(tap(&mut ui, &shell, 368, 638, 1500), None);
}
