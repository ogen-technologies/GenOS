#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_app_contract::{Text, communication::*};
use gen_shell::Shell;
use gen_ui::{Action, Effect, Phase, Renderer, UiState};
fn setup() -> (Shell, Box<UiState>) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    (shell, ui)
}
fn request(effect: Option<Effect>) -> Request {
    match effect {
        Some(Effect::Communication(r)) => r,
        _ => panic!("history request"),
    }
}
#[test]
fn leaving_pending_history_emits_one_exact_cancellation_even_after_lock() {
    let (_, mut ui) = setup();
    let pending = request(ui.activate(Action::Communication(Tab::Messages), 100));
    ui.revoke_private_content(200);
    let cancelled = request(ui.take_communication_request());
    assert_eq!(cancelled.generation, pending.generation);
    assert_eq!(
        cancelled.command,
        Command::CancelPending {
            generation: pending.generation
        }
    );
    assert_eq!(ui.take_communication_request(), None);
    ui.defer_communication_cancel(pending.generation);
    assert_eq!(request(ui.take_communication_request()), cancelled);
    assert_eq!(ui.take_communication_request(), None);
    ui.defer_communication_cancel(pending.generation + 1);
    assert_eq!(ui.take_communication_request(), None);
    assert!(!ui.complete_communication(
        pending.generation,
        projection(HistoryFilter::Messages, 1, false)
    ));
}
fn projection(filter: HistoryFilter, count: usize, detail: bool) -> Projection {
    let mut projection = Projection::EMPTY;
    projection.available = true;
    let mut page = HistoryPage::empty(filter);
    page.revision = 4;
    page.detail = detail;
    for (i, entry) in page.entries.iter_mut().take(count).enumerate() {
        *entry = Some(HistoryEntry {
            id: HistoryId {
                scope: [7; 32],
                value: i as u64 + 1,
            },
            kind: if filter == HistoryFilter::Messages {
                HistoryKind::IncomingSms
            } else {
                HistoryKind::IncomingCall
            },
            state: if filter == HistoryFilter::Messages {
                HistoryState::Received
            } else {
                HistoryState::Missed
            },
            number: Text::literal("0612345678"),
            text: Text::literal("Private bounded history"),
            timestamp_kind: gen_app_contract::communication::TimestampKind::Unknown,
            at: 20,
            subscription: 1,
            partial: false,
            continuation: None,
        });
    }
    projection.history = Some(page);
    projection
}
#[test]
fn page_requests_validate_scope_identity_generation_and_filters() {
    let (_, mut ui) = setup();
    let r = request(ui.activate(Action::Communication(Tab::Messages), 100));
    assert_eq!(
        r.command,
        Command::History {
            filter: HistoryFilter::Messages,
            cursor: None
        }
    );
    assert!(!ui.complete_communication(
        r.generation,
        projection(HistoryFilter::Calls(CallFilter::All), 1, false)
    ));
    let mut page = projection(HistoryFilter::Messages, 8, false);
    let mut wire = [3; 56];
    wire[48..].fill(0);
    wire[48] = 1;
    let cursor = HistoryCursor::from_service(wire).unwrap();
    page.history.as_mut().unwrap().next = Some(cursor);
    assert!(ui.complete_communication(r.generation, page));
    let next = request(ui.activate(Action::CommunicationHistoryPage(true), 200));
    assert_eq!(
        next.command,
        Command::History {
            filter: HistoryFilter::Messages,
            cursor: Some(cursor)
        }
    );
    assert!(
        !ui.complete_communication(r.generation, projection(HistoryFilter::Messages, 1, false))
    );
    assert!(ui.complete_communication(
        next.generation,
        projection(HistoryFilter::Messages, 2, false)
    ));
    let mut wrongscope = projection(HistoryFilter::Messages, 2, false);
    wrongscope.history.as_mut().unwrap().entries[1]
        .as_mut()
        .unwrap()
        .id
        .scope = [9; 32];
    let refresh = request(ui.activate(Action::CommunicationHistoryPage(false), 250));
    assert!(!ui.complete_communication(refresh.generation, wrongscope));
    assert!(ui.complete_communication(
        refresh.generation,
        projection(HistoryFilter::Messages, 2, false)
    ));
    assert_eq!(
        ui.activate(
            Action::CommunicationRoute(Route::HistoryEntry {
                filter: HistoryFilter::Messages,
                id: 999
            }),
            270
        ),
        None
    );
    let opened = request(ui.activate(
        Action::CommunicationRoute(Route::HistoryEntry {
            filter: HistoryFilter::Messages,
            id: 1,
        }),
        300,
    ));
    assert_eq!(
        opened.command,
        Command::OpenHistory {
            filter: HistoryFilter::Messages,
            id: HistoryId {
                scope: [7; 32],
                value: 1
            }
        }
    );
    assert!(ui.complete_communication(
        opened.generation,
        projection(HistoryFilter::Messages, 1, true)
    ));
    ui.close(400);
    assert_eq!(ui.communication_route(), Route::Messages);
    let back = request(ui.take_communication_request());
    assert_eq!(
        back.command,
        Command::History {
            filter: HistoryFilter::Messages,
            cursor: None
        }
    );
    ui.revoke_private_content(500);
    assert!(!ui.complete_communication(
        back.generation,
        projection(HistoryFilter::Messages, 1, false)
    ));
}
#[test]
fn rendering_paging_and_scrolling_are_bounded_without_allocations() {
    let (shell, mut ui) = setup();
    let r = request(ui.activate(Action::Communication(Tab::Messages), 1));
    assert!(ui.complete_communication(r.generation, projection(HistoryFilter::Messages, 8, false)));
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
    let mut arena = vec![gen_graphics::Command::EMPTY; gen_graphics::MAX_COMMANDS];
    renderer.render(&mut pixels, &mut ui, &shell, 1000);
    let (_, count) = allocations::measure(|| {
        ui.pointer(240, 750, Phase::Down, &shell, 1010);
        ui.pointer(240, 400, Phase::Move, &shell, 1200);
        ui.pointer(240, 390, Phase::Up, &shell, 1210);
        for now in [1210, 1300, 1500] {
            renderer.render(&mut pixels, &mut ui, &shell, now);
            let mut frame = gen_graphics::SceneFrame::new(&mut arena, 1);
            gpu.render(&mut frame, &mut ui, &shell, now, 4);
            assert!(frame.commands().is_ok());
        }
    });
    assert_eq!(count, allocations::Counts::default());
    assert_eq!(ui.modal(), Some(gen_ui::Modal::Communication));
    ui.revoke_private_content(1700);
    assert!(
        ui.activate(Action::CommunicationHistoryPage(true), 1710)
            .is_none()
    );
}
#[test]
fn detail_back_uses_the_preferred_hand_and_fragments_are_not_delivery_receipts() {
    for hand in gen_desktop::Handedness::ALL {
        let (shell, mut ui) = setup();
        ui.activate(Action::Handedness(hand), 0);
        let r = request(ui.activate(Action::Communication(Tab::Messages), 1));
        assert!(
            ui.complete_communication(r.generation, projection(HistoryFilter::Messages, 1, false))
        );
        let open = request(ui.activate(
            Action::CommunicationRoute(Route::HistoryEntry {
                filter: HistoryFilter::Messages,
                id: 1,
            }),
            20,
        ));
        let mut page = projection(HistoryFilter::Messages, 1, true);
        page.history.as_mut().unwrap().entries[0]
            .as_mut()
            .unwrap()
            .partial = true;
        assert!(ui.complete_communication(open.generation, page));
        let mut cache = vec![0; gen_ui::CACHE_PIXELS];
        let mut pixels = vec![0; gen_ui::PIXELS];
        let mut renderer = Renderer::new(&mut cache).unwrap();
        renderer.render(&mut pixels, &mut ui, &shell, 1000);
        let body = ui.launcher_layout(1000).communication_body();
        // Details have no compose action: do not reserve the list's 84 px row.
        let header = gen_ui::Rect::new(24, body.y, gen_ui::WIDTH as i32 - 48, 48);
        let back = gen_ui::layout::navigation::back(header, hand);
        assert_eq!(
            gen_ui::layout::hit_at(&ui, &shell, back.x + 24, back.y + 24, 1000),
            Some(Action::CommunicationRoute(Route::Messages))
        );
    }
}

#[test]
fn notification_opens_exact_conversation_without_a_visible_list_and_rejects_wrong_result() {
    use gen_app_contract::notifications::Target;
    let (_, mut ui) = setup();
    let target = Target::Conversation {
        subscription: 1,
        conversation: 42,
    };
    let r = request(ui.open_notification_target(target, 20));
    assert_eq!(r.command, Command::OpenNotification(target));
    let mut p = projection(HistoryFilter::Messages, 1, false);
    let id = HistoryId {
        scope: [7; 32],
        value: 42,
    };
    p.history.as_mut().unwrap().conversation = Some(id);
    p.history.as_mut().unwrap().entries[0].as_mut().unwrap().id = id;
    let mut wrong = p.clone();
    wrong
        .history
        .as_mut()
        .unwrap()
        .conversation
        .as_mut()
        .unwrap()
        .value = 43;
    assert!(!ui.complete_communication(r.generation, wrong));
    assert!(ui.complete_communication(r.generation, p));
    assert_eq!(ui.communication_route(), Route::Conversation { anchor: 42 });
    ui.close(30);
    assert_eq!(ui.communication_route(), Route::Messages);
    ui.lock_prompt(40);
    assert_eq!(ui.open_notification_target(target, 50), None);
}

#[test]
fn multiline_conversation_continuations_render_cold_warm_and_lock_without_allocations() {
    let (shell, mut ui) = setup();
    let anchor = HistoryId {
        scope: [7; 32],
        value: 1,
    };
    let r = request(ui.open_notification_target(
        gen_app_contract::notifications::Target::Conversation {
            subscription: 1,
            conversation: 1,
        },
        1,
    ));
    let mut p = projection(HistoryFilter::Messages, 2, false);
    let page = p.history.as_mut().unwrap();
    page.conversation = Some(anchor);
    for (i, entry) in page.entries.iter_mut().flatten().enumerate() {
        entry.id = anchor;
        entry.text = Text::literal(
            "Message conservé sur plusieurs lignes.\n\nUne nouvelle ligne garde son espacement et se replie selon la largeur. Aucun numéro privé réel dans cette donnée de test.",
        );
        entry.continuation = Some(Continuation {
            part: i as u8,
            total: 2,
        });
    }
    assert!(ui.complete_communication(r.generation, p));
    let mut cache = vec![0; gen_ui::CACHE_PIXELS];
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut renderer = Renderer::new(&mut cache).unwrap();
    let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
    let mut arena = vec![gen_graphics::Command::EMPTY; gen_graphics::MAX_COMMANDS];
    let (_, count) = allocations::measure(|| {
        for now in [1000, 1010] {
            renderer.render(&mut pixels, &mut ui, &shell, now);
            let mut frame = gen_graphics::SceneFrame::new(&mut arena, 1);
            gpu.render(&mut frame, &mut ui, &shell, now, 4);
            assert!(frame.commands().is_ok());
        }
        ui.pointer(240, 750, Phase::Down, &shell, 1100);
        ui.pointer(240, 400, Phase::Move, &shell, 1200);
        ui.pointer(240, 390, Phase::Up, &shell, 1210);
        renderer.render(&mut pixels, &mut ui, &shell, 1300);
        ui.lock_prompt(1400);
        renderer.render(&mut pixels, &mut ui, &shell, 1800);
    });
    assert_eq!(count, allocations::Counts::default());
    assert!(
        !ui.complete_communication(r.generation, projection(HistoryFilter::Messages, 1, false))
    );
}
