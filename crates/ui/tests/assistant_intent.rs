#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_shell::Shell;
use gen_system::assistant::intent as m;
use gen_ui::{
    Action, AssistantIntentControl as C, CACHE_PIXELS, Effect, PIXELS, Renderer, Screen, UiState,
};
fn request(effect: Option<Effect>) -> m::Request {
    let Some(Effect::AssistantIntent(r)) = effect else {
        panic!("native intent request")
    };
    r
}
fn fixture() -> (Shell, Box<UiState>, m::Request) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    let r = request(ui.activate(Action::AssistantIntent(C::Open(m::Source::Home)), 1));
    let mut p = m::Projection::unavailable(r);
    p.available = true;
    p.phase = m::Phase::Input;
    assert!(ui.apply_assistant_intent(p));
    (shell, ui, r)
}
fn type_input(ui: &mut UiState, text: &str) {
    ui.activate(Action::AssistantIntent(C::Focus), 2);
    for c in text.chars() {
        ui.activate(Action::Character(c), 3);
    }
}
#[test]
fn input_is_handed_off_once_by_exact_request_and_busy_preserves_draft_without_faking_success() {
    let (_, mut ui, old) = fixture();
    type_input(&mut ui, "Inspecter le projet");
    assert!(ui.assistant_intent_can_submit());
    let r = request(ui.activate(Action::AssistantIntent(C::Submit), 4));
    assert!(ui.take_assistant_intent_input(old).is_none());
    assert_eq!(
        ui.take_assistant_intent_input(r).unwrap().as_str(),
        "Inspecter le projet"
    );
    assert!(ui.take_assistant_intent_input(r).is_none());
    let mut busy = m::Projection::unavailable(r);
    busy.error = Some(gen_system::Error::Busy);
    assert!(ui.apply_assistant_intent(busy));
    assert!(ui.assistant_intent_can_submit());
    let retry = request(ui.activate(Action::AssistantIntent(C::Submit), 5));
    assert!(retry.generation > r.generation);
    assert_eq!(
        ui.take_assistant_intent_input(retry).unwrap().as_str(),
        "Inspecter le projet"
    );
    assert!(!ui.apply_assistant_intent(m::Projection::unavailable(r)));
}
#[test]
fn only_admitted_native_engine_replaces_home_search_and_lock_erases_input_and_late_projection() {
    let (_, mut ui, r) = fixture();
    type_input(&mut ui, "Texte privé");
    ui.navigate(Screen::Home, 10);
    assert!(ui.assistant_on_home());
    let open = request(ui.activate(Action::Search, 11));
    assert_eq!(open.command, m::Command::Open(m::Source::Home));
    let mut p = m::Projection::unavailable(open);
    p.available = true;
    p.phase = m::Phase::Input;
    assert!(ui.apply_assistant_intent(p));
    type_input(&mut ui, "Autre intention");
    ui.revoke_private_content(20);
    assert!(!ui.assistant_intent_visible());
    assert!(ui.assistant_intent_projection().is_none());
    assert!(!ui.assistant_on_home());
    assert!(!ui.apply_assistant_intent(m::Projection::unavailable(r)));
    let cancel = request(ui.take_assistant_request());
    assert_eq!(cancel.command, m::Command::Cancel);
    assert!(ui.take_assistant_intent_input(open).is_none());
}
#[test]
fn review_uses_host_run_and_step_rejects_partial_details_and_navigation_is_epoch_fenced() {
    let (_, mut ui, r) = fixture();
    let mut p = m::Projection::unavailable(r);
    p.available = true;
    p.revision = 2;
    p.run = 7;
    p.phase = m::Phase::Review;
    p.answer = m::Text::new("os.control wifi enabled=true").unwrap();
    p.review = Some(m::Review {
        run: 7,
        step: 9,
        tool: m::Tool::OsControl,
        label: m::Text::new("Activer le Wi-Fi").unwrap(),
        complete: false,
    });
    assert!(ui.apply_assistant_intent(p));
    assert!(
        ui.activate(Action::AssistantIntent(C::Confirm(true)), 10)
            .is_none()
    );
    assert!(ui.assistant_intent_target(C::Confirm(true), 10).is_none());
    let mut p = m::Projection::unavailable(r);
    p.available = true;
    p.revision = 3;
    p.run = 7;
    p.phase = m::Phase::Review;
    p.answer = m::Text::new("os.control wifi enabled=true").unwrap();
    p.review = Some(m::Review {
        run: 7,
        step: 9,
        tool: m::Tool::OsControl,
        label: m::Text::new("Activer le Wi-Fi").unwrap(),
        complete: true,
    });
    assert!(ui.apply_assistant_intent(p));
    let confirm = request(ui.activate(Action::AssistantIntent(C::Confirm(true)), 11));
    assert_eq!(
        confirm.command,
        m::Command::Confirm {
            run: 7,
            step: 9,
            approved: true
        }
    );
    assert!(!ui.assistant_intent_navigation(r, m::Destination::Home, 12));
    assert!(ui.assistant_intent_navigation(confirm, m::Destination::Home, 12));
    assert_eq!(ui.screen(), Screen::Home);
}
#[test]
fn bounded_progress_input_and_complete_review_render_on_both_paths_without_allocating() {
    use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
    let (shell, mut ui, r) = fixture();
    let mut p = m::Projection::unavailable(r);
    p.available = true;
    p.revision = 2;
    p.run = 7;
    p.phase = m::Phase::Review;
    p.task_count = 8;
    p.completed = 3;
    for (index, slot) in p.rows.iter_mut().enumerate() {
        *slot = Some(m::Row {
            step: index as u64 + 1,
            tool: m::Tool::StudioInspect,
            label: m::Text::new("Vérifier la structure du projet et ses composants").unwrap(),
            receipt: (index < 3).then_some(m::Receipt::Read),
        });
    }
    p.answer = m::Text::new(&"Détail canonique de l’opération. ".repeat(8)).unwrap();
    p.review = Some(m::Review {
        run: 7,
        step: 4,
        tool: m::Tool::StudioPatch,
        label: m::Text::new("Modifier la position du composant").unwrap(),
        complete: true,
    });
    assert!(ui.apply_assistant_intent(p));
    let mut pixels = vec![0; PIXELS];
    let mut memory = vec![0; CACHE_PIXELS];
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut cpu = Renderer::new(&mut memory).unwrap();
    let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
    let (_, counts) = allocations::measure(|| {
        cpu.render(&mut pixels, &mut ui, &shell, 1000);
        let mut frame = SceneFrame::new(&mut arena, 1000);
        gpu.prepare(&mut frame, &mut ui, &shell, 1000, 4)
            .unwrap()
            .commit(&mut gpu, &mut ui);
    });
    assert_eq!(counts, allocations::Counts::default());
}
#[test]
fn utf8_input_stays_within_512_bytes_and_typing_does_not_allocate() {
    let (_, mut ui, _) = fixture();
    let text = "é".repeat(256);
    ui.activate(Action::AssistantIntent(C::Focus), 2);
    let (_, counts) = allocations::measure(|| {
        for c in text.chars() {
            ui.activate(Action::Character(c), 3);
        }
        ui.activate(Action::Character('Z'), 3);
        ui.activate(Action::Character('\u{202e}'), 3);
    });
    assert_eq!(counts, allocations::Counts::default());
    let r = request(ui.activate(Action::AssistantIntent(C::Submit), 4));
    let input = ui.take_assistant_intent_input(r).unwrap();
    assert_eq!(input.as_str(), text);
    assert_eq!(input.as_str().len(), 512);
}
#[test]
fn communication_navigation_preserves_its_real_launch_effect_and_lock_discards_deferred_work() {
    let (_, mut ui, r) = fixture();
    assert!(ui.assistant_intent_navigation(r, m::Destination::Communication, 10));
    assert_eq!(ui.modal(), Some(gen_ui::Modal::Communication));
    assert!(matches!(
        ui.take_deferred_effect(),
        Some(Effect::Task(
            gen_app_contract::tasks::TaskIntent::Open { .. }
        ))
    ));
    assert!(ui.take_deferred_effect().is_none());
    let (_, mut ui, r) = fixture();
    assert!(ui.assistant_intent_navigation(r, m::Destination::Communication, 10));
    ui.revoke_private_content(11);
    assert!(ui.take_deferred_effect().is_none());
}
#[test]
fn committed_studio_revision_is_the_next_refresh_context_and_unavailable_replies_do_not_erase_it() {
    let mut ui = UiState::new();
    let old = m::Source::Studio {
        project: [7; 32],
        revision: 1,
    };
    let newer = m::Source::Studio {
        project: [7; 32],
        revision: 2,
    };
    let open = request(ui.activate(Action::AssistantIntent(C::Open(old)), 1));
    let mut p = m::Projection::unavailable(open);
    p.available = true;
    p.phase = m::Phase::Input;
    p.source = old;
    assert!(ui.apply_assistant_intent(p));
    type_input(&mut ui, "Renommer le composant");
    let submit = request(ui.activate(Action::AssistantIntent(C::Submit), 4));
    let mut done = m::Projection::unavailable(submit);
    done.available = true;
    done.source = newer;
    done.phase = m::Phase::Complete;
    assert!(ui.apply_assistant_intent(done));
    let refresh = request(ui.activate(Action::AssistantIntent(C::Refresh), 5));
    assert_eq!(refresh.command, m::Command::Open(newer));
    assert!(ui.apply_assistant_intent(m::Projection::unavailable(refresh)));
    let retry = request(ui.activate(Action::AssistantIntent(C::Refresh), 6));
    assert_eq!(retry.command, m::Command::Open(newer));
}
#[test]
fn purpose_is_an_explicit_bounded_input_choice_and_cannot_change_during_the_request() {
    let (_, mut ui, _) = fixture();
    assert_eq!(ui.assistant_intent_purpose(), m::Purpose::Question);
    ui.activate(Action::AssistantIntent(C::Purpose(m::Purpose::Change)), 2);
    type_input(&mut ui, "Renommer le bouton");
    let r = request(ui.activate(Action::AssistantIntent(C::Submit), 4));
    ui.activate(Action::AssistantIntent(C::Purpose(m::Purpose::Question)), 5);
    assert_eq!(
        ui.take_assistant_intent_input(r).unwrap().purpose(),
        m::Purpose::Change
    );
    let mut other = UiState::new();
    let r = request(other.activate(
        Action::AssistantIntent(C::Open(m::Source::Studio {
            project: [3; 32],
            revision: 1,
        })),
        1,
    ));
    assert_eq!(other.assistant_intent_purpose(), m::Purpose::Change);
    assert_eq!(
        r.command,
        m::Command::Open(m::Source::Studio {
            project: [3; 32],
            revision: 1
        })
    );
}
