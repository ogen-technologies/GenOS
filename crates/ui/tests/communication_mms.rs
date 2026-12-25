#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_app_contract::{Text, communication::*, notifications::Target};
use gen_shell::Shell;
use gen_ui::{Action, Effect, Renderer, UiState};
fn setup() -> (Shell, Box<UiState>) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    (shell, ui)
}
fn id() -> HistoryId {
    HistoryId {
        scope: [7; 32],
        value: 42,
    }
}
fn target() -> Target {
    Target::Conversation {
        subscription: 2,
        conversation: 42,
    }
}
fn request(effect: Option<Effect>) -> Request {
    if let Some(Effect::Communication(r)) = effect {
        r
    } else {
        panic!("request")
    }
}
fn projection() -> Projection {
    let mut p = Projection::EMPTY;
    p.available = true;
    let mut history = HistoryPage::empty(HistoryFilter::Messages);
    history.detail = true;
    history.revision = 7;
    history.entries[0] = Some(HistoryEntry {
        id: id(),
        kind: HistoryKind::IncomingMms,
        state: HistoryState::Received,
        at: 1805310000,
        timestamp_kind: TimestampKind::Utc,
        subscription: 2,
        number: Text::literal("0612345678"),
        text: Text::literal("Sujet de démonstration"),
        partial: false,
        continuation: None,
    });
    p.history = Some(history);
    let mut detail = MmsDetail {
        id: id(),
        revision: 9,
        state: HistoryState::Received,
        subject: Text::literal("Sujet de démonstration"),
        parts: [const { None }; PARTS],
        can_retrieve: false,
        network: Text::EMPTY,
        preview: None,
    };
    detail.parts[0] = Some(MmsPart {
        index: 0,
        name: Text::literal("Message.txt"),
        media_type: Text::literal("text/plain"),
        bytes: 780,
        text_preview: true,
    });
    detail.parts[1] = Some(MmsPart {
        index: 1,
        name: Text::literal("Photo.jpg"),
        media_type: Text::literal("image/jpeg"),
        bytes: 12000,
        text_preview: false,
    });
    p.mms = Some(detail);
    p
}
#[test]
fn notification_selects_exact_multimedia_record_and_never_downloads_automatically() {
    let (_, mut ui) = setup();
    let r = request(ui.open_notification_target(target(), 20));
    assert_eq!(r.command, Command::OpenNotification(target()));
    let mut wrong = projection();
    wrong.mms.as_mut().unwrap().id.value = 43;
    assert!(!ui.complete_communication(r.generation, wrong));
    let mut wrong = projection();
    wrong.history.as_mut().unwrap().entries[0]
        .as_mut()
        .unwrap()
        .subscription = 3;
    assert!(!ui.complete_communication(r.generation, wrong));
    let mut missing = projection();
    missing.mms = None;
    assert!(!ui.complete_communication(r.generation, missing));
    assert!(ui.complete_communication(r.generation, projection()));
    assert_eq!(
        ui.communication_route(),
        Route::HistoryEntry {
            filter: HistoryFilter::Messages,
            id: 42
        }
    );
    assert!(
        ui.activate(
            Action::CommunicationMms(MmsCommand::Retrieve {
                id: id(),
                revision: 9
            }),
            30
        )
        .is_none()
    );
    assert!(
        ui.activate(
            Action::CommunicationMms(MmsCommand::ReadPart {
                id: id(),
                revision: 9,
                part: 1,
                offset: 0
            }),
            40
        )
        .is_none(),
        "unsupported decoder cannot be activated"
    );
}
#[test]
fn text_pages_are_bound_to_message_part_revision_offset_and_lock() {
    let (_, mut ui) = setup();
    let r = request(ui.open_notification_target(target(), 20));
    assert!(ui.complete_communication(r.generation, projection()));
    let cmd = MmsCommand::ReadPart {
        id: id(),
        revision: 9,
        part: 0,
        offset: 0,
    };
    assert!(
        ui.activate(
            Action::CommunicationMms(MmsCommand::ReadPart {
                id: id(),
                revision: 8,
                part: 0,
                offset: 0
            }),
            30
        )
        .is_none()
    );
    let r = request(ui.activate(Action::CommunicationMms(cmd), 40));
    assert_eq!(r.command, cmd.command());
    assert!(ui.activate(Action::CommunicationMms(cmd), 41).is_none());
    let mut p = projection();
    p.mms.as_mut().unwrap().preview = Some(MmsPreview {
        part: 0,
        offset: 1,
        next: Some(500),
        text: Text::literal("Corps privé de démonstration"),
        error: None,
    });
    assert!(!ui.complete_communication(r.generation, p.clone()));
    p.mms.as_mut().unwrap().preview.as_mut().unwrap().offset = 0;
    assert!(ui.complete_communication(r.generation, p));
    let next = request(ui.activate(
        Action::CommunicationMms(MmsCommand::ReadPart {
            id: id(),
            revision: 9,
            part: 0,
            offset: 500,
        }),
        60,
    ));
    ui.revoke_private_content(70);
    assert!(!ui.complete_communication(next.generation, projection()));
    assert!(ui.activate(Action::CommunicationMms(cmd), 80).is_none());
}
#[test]
fn mms_details_and_text_cold_warm_gpu_gestures_and_lock_do_not_allocate() {
    for hand in gen_desktop::Handedness::ALL {
        let (shell, mut ui) = setup();
        ui.activate(Action::Handedness(hand), 0);
        let r = request(ui.open_notification_target(target(), 20));
        assert!(ui.complete_communication(r.generation, projection()));
        let mut cache = vec![0; gen_ui::CACHE_PIXELS];
        let mut pixels = vec![0; gen_ui::PIXELS];
        let mut renderer = Renderer::new(&mut cache).unwrap();
        let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
        let mut arena = vec![gen_graphics::Command::EMPTY; gen_graphics::MAX_COMMANDS];
        let (_, counts) = allocations::measure(|| {
            for now in [1000, 1100] {
                renderer.render(&mut pixels, &mut ui, &shell, now);
                let mut frame = gen_graphics::SceneFrame::new(&mut arena, 1);
                gpu.render(&mut frame, &mut ui, &shell, now, 4);
                assert!(frame.commands().is_ok());
            }
            let r = request(ui.activate(
                Action::CommunicationMms(MmsCommand::ReadPart {
                    id: id(),
                    revision: 9,
                    part: 0,
                    offset: 0,
                }),
                1200,
            ));
            let mut p = projection();
            p.mms.as_mut().unwrap().preview = Some(MmsPreview {
                part: 0,
                offset: 0,
                next: Some(512),
                text: Text::literal(
                    "Texte de démonstration.\n\nLa lecture conserve les paragraphes et la portée du message.",
                ),
                error: None,
            });
            assert!(ui.complete_communication(r.generation, p));
            for now in [1300, 1400] {
                renderer.render(&mut pixels, &mut ui, &shell, now);
                let mut frame = gen_graphics::SceneFrame::new(&mut arena, 1);
                gpu.render(&mut frame, &mut ui, &shell, now, 4);
                assert!(frame.commands().is_ok());
            }
            ui.pointer(300, 500, gen_ui::Phase::Down, &shell, 1500);
            ui.pointer(300, 420, gen_ui::Phase::Move, &shell, 1530);
            ui.pointer(300, 420, gen_ui::Phase::Up, &shell, 1560);
            renderer.render(&mut pixels, &mut ui, &shell, 1600);
            ui.lock_prompt(1700);
            renderer.render(&mut pixels, &mut ui, &shell, 1800);
        });
        assert_eq!(counts, allocations::Counts::default());
    }
}
