#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_app_contract::{
    AppId, AppInstanceId, Subject, Text,
    project_credentials::{Command, Decision, Kind, Request, Scope},
    project_review::Transport,
};
use gen_graphics::{Command as DrawCommand, MAX_COMMANDS, SceneFrame};
use gen_hal::KeyCode;
use gen_shell::Shell;
use gen_ui::{
    Action, CACHE_PIXELS, Effect, PIXELS, Phase, ProjectCredentialControl as Control, Renderer,
    UiState,
};
fn fixture() -> (Shell, Box<UiState>) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    ui.activate(Action::Launch(AppId::Notes), 0);
    (shell, ui)
}
fn request(token: u64, kind: Kind, existing: u64) -> Request {
    Request {
        token,
        scope: Scope {
            application: AppId::Notes,
            instance: AppInstanceId {
                subject: Subject::Notes,
                generation: 1,
            },
            epoch: 2,
            project: [0x34; 32],
            revision: 4,
            connection: 9,
            slot: 7,
        },
        kind,
        host: Text::literal("api.example.invalid"),
        port: 443,
        transport: Transport::Http,
        stored_revision: existing,
    }
}
fn present(shell: &Shell, ui: &mut UiState, now: u64) -> Vec<u32> {
    let mut scratch = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    Renderer::new(&mut scratch)
        .unwrap()
        .render(&mut pixels, ui, shell, now);
    pixels
}
fn type_text(ui: &mut UiState, text: &str) {
    for c in text.chars() {
        assert!(ui.key(KeyCode::Character(c), 1002).is_none());
    }
}
#[test]
fn protected_input_is_exclusive_bounded_masked_and_moved_once() {
    let (shell, mut ui) = fixture();
    assert!(ui.show_project_credentials(request(1, Kind::Basic, 0), 1000));
    assert!(
        !ui.show_project_review(
            gen_app_contract::project_review::Review {
                token: 9,
                epoch: 2,
                app: AppId::Notes,
                project_revision: 4,
                request_id: 9,
                host: Text::literal("api.example.invalid"),
                port: 443,
                transport: Transport::Http,
                tls: true,
                operation: Text::literal("Late operation"),
                input_summary: Text::literal("One number"),
            },
            1000
        ),
        "a late I/O review cannot steal protected input or block its controls"
    );
    assert!(ui.keyboard().context().sensitive);
    assert!(
        ui.activate(Action::ProjectCredential(Control::Submit), 1000)
            .is_none()
    );
    present(&shell, &mut ui, 1001);
    type_text(&mut ui, "fixture-user");
    ui.key(KeyCode::Enter, 1002);
    type_text(&mut ui, "fixture-secret");
    assert!(
        ui.activate(
            Action::AssistantIntent(gen_ui::AssistantIntentControl::Open(
                gen_system::assistant::intent::Source::Home
            )),
            1003
        )
        .is_none()
    );
    assert!(ui.activate(Action::Launch(AppId::Camera), 1003).is_none());
    let command = Command {
        token: 1,
        epoch: 2,
        decision: Decision::Save,
    };
    assert_eq!(
        ui.activate(Action::ProjectCredential(Control::Submit), 1004),
        Some(Effect::ProjectCredential(command))
    );
    assert!(
        ui.take_project_credential_secrets(Command {
            token: 2,
            ..command
        })
        .is_none()
    );
    let (username, secret) = ui.take_project_credential_secrets(command).unwrap();
    assert_eq!(username.as_bytes(), b"fixture-user");
    assert_eq!(secret.as_bytes(), b"fixture-secret");
    assert!(ui.take_project_credential_secrets(command).is_none());
    assert!(!ui.finish_project_credentials(1, 1, 1005));
    assert!(ui.finish_project_credentials(1, 2, 1005));
    assert!(ui.project_credentials().is_none());
    assert!(!ui.show_project_credentials(request(1, Kind::Basic, 0), 1006));
}
#[test]
fn replacement_and_deletion_require_a_separate_presented_review() {
    let (shell, mut ui) = fixture();
    ui.show_project_credentials(request(1, Kind::Bearer, 18), 1000);
    present(&shell, &mut ui, 1001);
    type_text(&mut ui, "new-private-token");
    assert!(
        ui.activate(Action::ProjectCredential(Control::Submit), 1002)
            .is_none()
    );
    assert!(
        ui.activate(Action::ProjectCredential(Control::Confirm), 1002)
            .is_none()
    );
    present(&shell, &mut ui, 1003);
    let save = Command {
        token: 1,
        epoch: 2,
        decision: Decision::Save,
    };
    assert_eq!(
        ui.activate(Action::ProjectCredential(Control::Confirm), 1004),
        Some(Effect::ProjectCredential(save))
    );
    assert!(ui.take_project_credential_secrets(save).is_some());
    assert!(ui.retry_project_credentials(1, 2, 1005));
    assert!(
        ui.activate(Action::ProjectCredential(Control::Submit), 1006)
            .is_none(),
        "retry requires a new secret"
    );
    ui.activate(Action::ToggleKeyboard, 1007);
    present(&shell, &mut ui, 1400);
    assert!(
        ui.activate(Action::ProjectCredential(Control::Delete), 1401)
            .is_none()
    );
    assert!(
        ui.activate(Action::ProjectCredential(Control::Confirm), 1401)
            .is_none()
    );
    present(&shell, &mut ui, 1402);
    let delete = Command {
        token: 1,
        epoch: 2,
        decision: Decision::Delete,
    };
    assert_eq!(
        ui.activate(Action::ProjectCredential(Control::Confirm), 1403),
        Some(Effect::ProjectCredential(delete))
    );
    assert!(ui.take_project_credential_secrets(delete).is_none());
}
#[test]
fn lock_replacement_and_pointer_fences_erase_and_cannot_approve_stale_input() {
    let (shell, mut ui) = fixture();
    ui.show_project_credentials(request(1, Kind::Bearer, 0), 1000);
    present(&shell, &mut ui, 1001);
    type_text(&mut ui, "private-token");
    let target = ui.project_credential_target(Control::Submit).unwrap();
    let (x, y) = (target.x + target.w / 2, target.y + target.h / 2);
    ui.pointer(x, y, Phase::Down, &shell, 1002);
    assert!(ui.show_project_credentials(request(2, Kind::Bearer, 0), 1003));
    assert!(ui.pointer(x, y, Phase::Up, &shell, 1004).is_none());
    assert!(!ui.project_credentials_pending());
    present(&shell, &mut ui, 1005);
    assert!(
        ui.activate(Action::ProjectCredential(Control::Submit), 1006)
            .is_none()
    );
    type_text(&mut ui, "new-private-token");
    ui.revoke_private_content(1007);
    assert!(ui.project_credentials().is_none());
    assert!(ui.project_credential_target(Control::Submit).is_none());
    assert!(
        ui.take_project_credential_secrets(Command {
            token: 2,
            epoch: 2,
            decision: Decision::Save
        })
        .is_none()
    );
}
#[test]
fn same_length_secrets_produce_the_same_pixels_and_warm_paint_allocates_nothing() {
    let mut images = Vec::new();
    for token in ["secret-alpha", "secret-bravo"] {
        let (shell, mut ui) = fixture();
        ui.show_project_credentials(request(1, Kind::Bearer, 0), 1000);
        present(&shell, &mut ui, 1001);
        type_text(&mut ui, token);
        images.push(present(&shell, &mut ui, 1200));
    }
    assert_eq!(
        images[0], images[1],
        "only masks, not secret characters, may enter paint"
    );
    for hand in gen_desktop::Handedness::ALL {
        let (shell, mut ui) = fixture();
        ui.activate(Action::Handedness(hand), 0);
        ui.show_project_credentials(request(1, Kind::Basic, 0), 1000);
        present(&shell, &mut ui, 1001);
        let g = gen_ui::layout::project_credentials::layout(hand, ui.keyboard().visible());
        assert_eq!(
            g.back,
            gen_ui::layout::navigation::back(
                gen_ui::Rect::new(g.panel.x + 16, g.panel.y + 12, g.panel.w - 32, 48),
                hand
            )
        );
        let mut scratch = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        let mut arena = vec![DrawCommand::EMPTY; MAX_COMMANDS];
        let mut cpu = Renderer::new(&mut scratch).unwrap();
        let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
        let (_, counts) = allocations::measure(|| {
            for now in [1200, 1400, 1600] {
                cpu.render(&mut pixels, &mut ui, &shell, now);
                let mut frame = SceneFrame::new(&mut arena, now);
                gpu.prepare(&mut frame, &mut ui, &shell, now, 4)
                    .unwrap()
                    .commit(&mut gpu, &mut ui);
            }
        });
        assert_eq!(counts, allocations::Counts::default());
    }
}
#[test]
fn bearer_capacity_and_long_destination_are_explicit_before_private_input() {
    let (shell, mut ui) = fixture();
    let mut r = request(1, Kind::Bearer, 0);
    r.host = Text::new(&format!(
        "{}.{}.{}.{}",
        "a".repeat(63),
        "b".repeat(63),
        "c".repeat(63),
        "d".repeat(61)
    ))
    .unwrap();
    assert!(ui.show_project_credentials(r, 1000));
    assert!(!ui.keyboard().focused());
    present(&shell, &mut ui, 1001);
    assert!(
        ui.activate(Action::ProjectCredential(Control::Confirm), 1002)
            .is_none()
    );
    assert!(ui.keyboard().context().sensitive);
    type_text(&mut ui, &"a".repeat(1100));
    assert!(
        ui.activate(Action::ProjectCredential(Control::Submit), 1003)
            .is_none(),
        "overflow must never save a truncated token"
    );
    ui.key(KeyCode::Backspace, 1004);
    assert!(
        ui.activate(Action::ProjectCredential(Control::Submit), 1005)
            .is_none(),
        "an overflowed field needs an explicit clear"
    );
    let clear = |ui: &mut UiState, now| {
        if !ui.keyboard().visible() {
            ui.activate(Action::ToggleKeyboard, now);
        }
        let (_, r) = (0..gen_ui::keyboard::layout::KEY_COUNT)
            .filter_map(|n| ui.keyboard().key_at(n))
            .find(|(key, _)| *key == gen_ui::keyboard::Key::Clear)
            .unwrap();
        ui.pointer(r.x + r.w / 2, r.y + r.h / 2, Phase::Down, &shell, now);
        assert!(
            ui.pointer(r.x + r.w / 2, r.y + r.h / 2, Phase::Up, &shell, now + 1)
                .is_none()
        );
    };
    clear(&mut ui, 1100);
    type_text(&mut ui, "not a valid bearer");
    assert!(
        ui.activate(Action::ProjectCredential(Control::Submit), 1102)
            .is_none(),
        "invalid input must not be silently stripped"
    );
    clear(&mut ui, 1200);
    type_text(&mut ui, &"a".repeat(1024));
    let command = Command {
        token: 1,
        epoch: 2,
        decision: Decision::Save,
    };
    assert_eq!(
        ui.activate(Action::ProjectCredential(Control::Submit), 1202),
        Some(Effect::ProjectCredential(command))
    );
    let (username, secret) = ui.take_project_credential_secrets(command).unwrap();
    assert!(username.as_bytes().is_empty());
    assert_eq!(secret.as_bytes().len(), 1024);
}
