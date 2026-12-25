//! Public call controls never expose private routes or invent transport success.
#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_app_contract::telephony::*;
use gen_shell::Shell;
use gen_ui::{Action, Effect, Phase, Renderer, UiState, layout};
fn projection(state: CallState) -> PublicCalls {
    let mut p = PublicCalls {
        revision: 1,
        modem_epoch: 4,
        allowed: true,
        reconciliation_required: false,
        ..PublicCalls::EMPTY
    };
    p.calls[0] = Some(PublicCall {
        call: Call {
            id: CallId::from_raw(7).unwrap(),
            subscription: SubscriptionId::from_raw(3).unwrap(),
            state,
            network_id: None,
            emergency: false,
        },
        hold_supported: true,
        pending: false,
    });
    p
}
fn fixture(state: CallState) -> (Shell, UiState) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    assert!(ui.apply_public_calls(projection(state), 100));
    (shell, ui)
}
#[test]
fn incoming_locked_call_accepts_answer_and_hangup_without_unlock_or_other_authority() {
    let (shell, mut ui) = fixture(CallState::Incoming);
    ui.lock_prompt(200);
    assert!(ui.session_covered());
    assert!(ui.public_calls_expanded());
    let call = ui.public_call(0).unwrap().call;
    assert_eq!(
        ui.activate(Action::CallControl(call.id, CallAction::Hold), 220),
        None
    );
    let r = layout::calls::Layout::new(&ui, 220).action(0, false, &ui);
    assert_eq!(
        layout::hit_at(&ui, &shell, r.x + 50, r.y + 22, 220),
        Some(Action::CallControl(call.id, CallAction::Answer))
    );
    ui.pointer(r.x + 50, r.y + 22, Phase::Down, &shell, 230);
    let Some(Effect::CallAction(request)) = ui.pointer(r.x + 50, r.y + 22, Phase::Up, &shell, 250)
    else {
        panic!("answer")
    };
    assert_eq!(request.call, call.id);
    assert_eq!(request.subscription, call.subscription);
    assert_eq!(request.modem_epoch, 4);
    assert!(ui.session_covered());
    assert_eq!(ui.public_call(0).unwrap().call.state, CallState::Incoming);
    assert_eq!(
        ui.activate(Action::CallControl(call.id, CallAction::Answer), 251),
        None,
        "duplicate pending control"
    );
    assert!(ui.complete_call_action(request, Ok(())));
    let mut active = projection(CallState::Active);
    active.revision += 1;
    assert!(ui.apply_public_calls(active, 270));
    assert!(!ui.call_action_enabled(call.id, CallAction::Hold));
    assert!(ui.call_action_enabled(call.id, CallAction::Hangup));
    assert!(ui.session_covered());
}
#[test]
fn identities_modem_epochs_and_observed_states_reject_stale_requests_and_touches() {
    let (shell, mut ui) = fixture(CallState::Incoming);
    let r = layout::calls::Layout::new(&ui, 120).action(0, false, &ui);
    ui.pointer(r.x + 40, r.y + 20, Phase::Down, &shell, 120);
    let mut active = projection(CallState::Active);
    active.revision = 2;
    assert!(ui.apply_public_calls(active, 130));
    assert_eq!(
        ui.pointer(r.x + 40, r.y + 20, Phase::Up, &shell, 150),
        None,
        "old answer cannot become hold"
    );
    let call = ui.public_call(0).unwrap().call;
    let Some(Effect::CallAction(request)) =
        ui.activate(Action::CallControl(call.id, CallAction::Hold), 160)
    else {
        panic!("hold")
    };
    let mut replacement = projection(CallState::Incoming);
    replacement.modem_epoch = 5;
    assert!(ui.apply_public_calls(replacement, 170));
    assert!(!ui.complete_call_action(request, Ok(())));
    assert!(!ui.apply_public_calls(active, 180));
    assert!(!ui.call_action_enabled(CallId::from_raw(900).unwrap(), CallAction::Hangup));
}
#[test]
fn minimize_and_back_gesture_preserve_the_underlying_route_and_preferred_hand() {
    for hand in gen_desktop::Handedness::ALL {
        let (shell, mut ui) = fixture(CallState::Incoming);
        ui.activate(Action::Handedness(hand), 1);
        let before = ui.screen();
        let modal = ui.modal();
        let r = layout::calls::Layout::new(&ui, 200).back;
        assert_eq!(r.x > 240, hand == gen_desktop::Handedness::Right);
        assert_eq!(
            layout::hit_at(&ui, &shell, r.x + 24, r.y + 24, 200),
            Some(Action::CallMinimize)
        );
        ui.close(210);
        assert!(!ui.public_calls_expanded());
        assert_eq!(ui.screen(), before);
        assert_eq!(ui.modal(), modal);
        ui.activate(Action::CallExpand, 230);
        let x = |x| hand.x(x, 0, gen_ui::WIDTH as i32);
        ui.pointer(x(6), 420, Phase::Down, &shell, 250);
        ui.pointer(x(200), 422, Phase::Move, &shell, 350);
        ui.pointer(x(320), 422, Phase::Up, &shell, 420);
        assert!(!ui.public_calls_expanded());
        assert_eq!(ui.screen(), before);
        assert_eq!(ui.modal(), modal);
    }
}
#[test]
fn public_calls_render_and_hit_test_without_allocations_and_retire_animation_deadline() {
    let (shell, mut ui) = fixture(CallState::Incoming);
    ui.activate(Action::ReducedMotion, 101);
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
    let mut arena = vec![gen_graphics::Command::EMPTY; gen_graphics::MAX_COMMANDS];
    let (_, counts) = allocations::measure(|| {
        ui.expand_calls(false, 200);
        ui.expand_calls(true, 250);
        for now in [250, 300, 400, 500, 501] {
            renderer.render(&mut pixels, &mut ui, &shell, now);
            let mut frame = gen_graphics::SceneFrame::new(&mut arena, 1);
            gpu.render(&mut frame, &mut ui, &shell, now, 4);
            assert!(frame.commands().is_ok());
        }
        ui.lock_prompt(600);
        renderer.render(&mut pixels, &mut ui, &shell, 1000);
    });
    assert_eq!(counts, allocations::Counts::default());
    assert!(!ui.animating(2000));
    let mut ended = projection(CallState::Ended);
    ended.revision = 2;
    assert!(ui.apply_public_calls(ended, 2100));
    assert_eq!(ui.public_call_count(), 0);
    assert!(!ui.public_calls_visible());
}
#[test]
fn four_calls_share_safe_targets_and_disabled_capabilities_are_not_actionable() {
    let (_, mut ui) = fixture(CallState::Incoming);
    let mut p = projection(CallState::Incoming);
    p.revision = 2;
    for (i, slot) in p.calls.iter_mut().enumerate() {
        *slot = Some(PublicCall {
            call: Call {
                id: CallId::from_raw(i as u64 + 1).unwrap(),
                subscription: SubscriptionId::from_raw(3).unwrap(),
                state: if i == 0 {
                    CallState::Incoming
                } else {
                    CallState::Active
                },
                network_id: Some(999),
                emergency: false,
            },
            pending: false,
            hold_supported: false,
        });
    }
    assert!(ui.apply_public_calls(p, 300));
    let l = layout::calls::Layout::new(&ui, 300);
    for i in 0..4 {
        let call = ui.public_call(i).unwrap().call;
        assert_eq!(call.network_id, None);
        let row = l.row(i);
        let action = l.action(i, true, &ui);
        assert!(row.y >= 150 && row.y + row.h <= gen_ui::HEIGHT as i32 - 24);
        assert!(
            row.contains(action.x, action.y)
                && row.contains(action.x + action.w - 1, action.y + action.h - 1)
        );
        assert!(!ui.call_action_enabled(call.id, CallAction::Hold));
    }
    ui.key(gen_hal::KeyCode::Character('x'), 310);
    assert!(ui.public_calls_expanded());
    ui.key(gen_hal::KeyCode::Escape, 320);
    assert!(!ui.public_calls_expanded());
    let mut duplicate = p;
    duplicate.revision += 1;
    duplicate.calls[1] = duplicate.calls[0];
    assert!(!ui.apply_public_calls(duplicate, 350));
}
#[test]
fn invalid_pointer_coordinates_cancel_call_capture_and_do_not_activate() {
    let (shell, mut ui) = fixture(CallState::Incoming);
    let r = layout::calls::Layout::new(&ui, 200).action(0, false, &ui);
    ui.pointer(r.x + 10, r.y + 20, Phase::Down, &shell, 200);
    assert_eq!(
        ui.pointer(i32::MIN, i32::MAX, Phase::Move, &shell, 210),
        None
    );
    assert_eq!(ui.pointer(r.x + 10, r.y + 20, Phase::Up, &shell, 220), None);
    assert_eq!(ui.public_call(0).unwrap().call.state, CallState::Incoming);
}

#[test]
fn journal_call_notification_cannot_be_confused_with_a_live_call_identity() {
    let (_, mut ui) = fixture(CallState::Active);
    ui.expand_calls(false, 200);
    let effect = ui.open_notification_target(
        gen_app_contract::notifications::Target::CallHistory {
            subscription: 3,
            entry: 7,
        },
        210,
    );
    let Some(Effect::Communication(request)) = effect else {
        panic!("history request")
    };
    assert_eq!(
        request.command,
        gen_app_contract::communication::Command::OpenNotification(
            gen_app_contract::notifications::Target::CallHistory {
                subscription: 3,
                entry: 7
            }
        )
    );
    assert!(!ui.public_calls_expanded());
    assert_eq!(ui.public_call(0).unwrap().call.state, CallState::Active);
}
