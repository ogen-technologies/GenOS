#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_app_contract::{
    AppId, Text,
    project_review::{Review, Transport},
};
use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_hal::KeyCode;
use gen_shell::Shell;
use gen_ui::{Action, CACHE_PIXELS, Effect, PIXELS, Phase, Renderer, UiState};
fn fixture() -> (Shell, Box<UiState>) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    ui.activate(Action::Launch(AppId::Notes), 0);
    (shell, ui)
}
fn review(token: u64, epoch: u64) -> Review {
    Review {
        token,
        epoch,
        app: AppId::Notes,
        project_revision: 3,
        request_id: 4,
        host: Text::literal("api.example.invalid"),
        port: 443,
        transport: Transport::Http,
        tls: true,
        operation: Text::literal("Publier une valeur"),
        input_summary: Text::literal("Nombre · 8 octets"),
    }
}
fn presented(shell: &Shell, ui: &mut UiState, now: u64) {
    let mut memory = vec![0; CACHE_PIXELS];
    let mut pixels = vec![0; PIXELS];
    Renderer::new(&mut memory)
        .unwrap()
        .render(&mut pixels, ui, shell, now);
}
#[test]
fn approval_requires_an_exact_explicit_action_and_preserves_review_on_busy() {
    let (shell, mut ui) = fixture();
    assert!(ui.show_project_review(review(1, 2), 1000));
    assert!(
        ui.activate(Action::ProjectReviewDecision(1, 2, true), 1000)
            .is_none(),
        "an unseen review cannot authorize"
    );
    assert!(ui.project_review_target(true).is_none());
    presented(&shell, &mut ui, 1000);
    assert!(ui.activate(Action::Close, 1001).is_none());
    assert!(
        ui.key(KeyCode::Enter, 1002).is_none(),
        "Enter without selection is never approval"
    );
    assert!(
        ui.activate(Action::ProjectReviewDecision(2, 2, true), 1003)
            .is_none()
    );
    assert!(
        ui.activate(Action::ProjectReviewDecision(1, 1, true), 1004)
            .is_none()
    );
    ui.key(KeyCode::Tab, 1005);
    assert_eq!(
        ui.key(KeyCode::Enter, 1006),
        Some(Effect::ProjectReviewDecision(1, 2, false))
    );
    assert!(ui.project_review_pending());
    assert!(ui.project_review_target(true).is_none());
    assert!(
        ui.activate(Action::ProjectReviewDecision(1, 2, true), 1007)
            .is_none()
    );
    assert!(!ui.retry_project_review(2, 2, 1008));
    assert!(!ui.finish_project_review(1, 1, 1008));
    assert!(ui.retry_project_review(1, 2, 1009));
    assert_eq!(
        ui.project_review().unwrap().host.as_str(),
        "api.example.invalid"
    );
    assert_eq!(
        ui.activate(Action::ProjectReviewDecision(1, 2, true), 1010),
        Some(Effect::ProjectReviewDecision(1, 2, true))
    );
    assert!(ui.finish_project_review(1, 2, 1011));
    assert!(ui.project_review().is_none());
    assert!(
        !ui.show_project_review(review(1, 2), 1012),
        "completed review cannot be replayed"
    );
}
#[test]
fn replaced_review_cannot_inherit_a_touch_and_lock_discards_every_target() {
    let (shell, mut ui) = fixture();
    assert!(ui.show_project_review(review(1, 2), 1000));
    presented(&shell, &mut ui, 1000);
    let target = ui.project_review_target(true).unwrap();
    let (x, y) = (target.x + target.w / 2, target.y + target.h / 2);
    ui.pointer(x, y, Phase::Down, &shell, 1001);
    assert!(ui.show_project_review(review(2, 2), 1002));
    assert!(ui.pointer(x, y, Phase::Up, &shell, 1003).is_none());
    assert!(!ui.project_review_pending());
    presented(&shell, &mut ui, 1003);
    ui.pointer(x, y, Phase::Down, &shell, 1004);
    assert_eq!(
        ui.pointer(x, y, Phase::Up, &shell, 1005),
        Some(Effect::ProjectReviewDecision(2, 2, true))
    );
    ui.revoke_private_content(1006);
    assert!(ui.project_review().is_none());
    assert!(ui.project_review_target(true).is_none());
    assert!(
        ui.activate(Action::ProjectReviewDecision(2, 2, true), 1007)
            .is_none()
    );
    assert!(!ui.show_project_review(review(2, 2), 1008));
}
#[test]
fn handed_targets_and_complete_wrapped_metadata_share_zero_allocation_rendering() {
    for hand in gen_desktop::Handedness::ALL {
        let (shell, mut ui) = fixture();
        ui.activate(Action::Handedness(hand), 0);
        let mut review = review(1, 2);
        review.host = Text::new(&format!(
            "{}.{}.{}.{}",
            "a".repeat(63),
            "b".repeat(63),
            "c".repeat(63),
            "d".repeat(61)
        ))
        .unwrap();
        assert!(ui.show_project_review(review, 1000));
        presented(&shell, &mut ui, 1000);
        let g = gen_ui::layout::project_review::layout(hand);
        assert_eq!(
            g.back,
            gen_ui::layout::navigation::back(
                gen_ui::Rect::new(g.panel.x + 16, g.panel.y + 16, g.panel.w - 32, 48),
                hand
            )
        );
        assert_eq!(ui.project_review_target(true), Some(g.allow));
        assert_eq!(g.allow.x < g.refuse.x, hand.mirrored());
        let mut memory = vec![0; CACHE_PIXELS];
        let mut pixels = vec![0; PIXELS];
        let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
        let mut cpu = Renderer::new(&mut memory).unwrap();
        let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
        let (_, counts) = allocations::measure(|| {
            for now in [1000, 1200, 1400] {
                cpu.render(&mut pixels, &mut ui, &shell, now);
                let mut frame = SceneFrame::new(&mut arena, now);
                gpu.prepare(&mut frame, &mut ui, &shell, now, 4)
                    .unwrap()
                    .commit(&mut gpu, &mut ui);
            }
        });
        assert_eq!(counts, allocations::Counts::default());
        assert!(pixels.iter().any(|p| *p != 0));
    }
}
