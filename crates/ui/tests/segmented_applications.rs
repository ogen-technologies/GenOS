//! Complete 128-node rendering/input and retirement share the legacy host path.
#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_app_contract::{
    AppId, Text,
    scene::{
        AppEvent, AppScene, Node, NodeKind, ViewportMetrics,
        segmented::{PointerPhase, SceneSet},
    },
};
use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_ui::{Action, CACHE_PIXELS, Effect, PIXELS, Phase, Renderer, UiState};
fn scene_set(generation: u64, last: &str) -> SceneSet {
    SceneSet::from_segments(
        generation,
        (0..4).map(|chunk| {
            let mut s = AppScene {
                viewport: Some(ViewportMetrics {
                    revision: 1,
                    ..ViewportMetrics::legacy()
                }),
                ..AppScene::default()
            };
            for (index, slot) in s.nodes.iter_mut().enumerate() {
                let n = chunk * 32 + index;
                *slot = Some(Node {
                    id: (n + 1) as u16,
                    kind: NodeKind::Button,
                    x: (n % 8 * 56 + 4) as u16,
                    y: (n / 8 * 38) as u16,
                    width: 36,
                    height: 36,
                    text: Text::new(if n == 127 { last } else { "·" }).unwrap(),
                    value: 0,
                });
            }
            s
        }),
    )
    .unwrap()
}
fn fixture() -> (Shell, Box<UiState>, u64) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    let Some(Effect::Task(gen_app_contract::tasks::TaskIntent::Open { request, .. })) =
        ui.activate(Action::Launch(AppId::Notes), 0)
    else {
        panic!("native task request")
    };
    (shell, ui, request)
}
#[test]
fn fourth_segment_is_rendered_hit_tested_and_locally_invalidated_without_allocations() {
    let (shell, mut ui, request) = fixture();
    let set = scene_set(1, "A");
    assert!(ui.complete_application_set(AppId::Notes, request, set, None, 1));
    let target = ui
        .application_target(128, 1000)
        .expect("last node interactive and visible");
    assert_eq!(
        gen_ui::layout::hit(
            &ui,
            &shell,
            target.x + target.w / 2,
            target.y + target.h / 2
        ),
        Some(Action::AppEvent(AppId::Notes, AppEvent::Activate(128)))
    );
    assert_eq!(ui.application_targets(1000).count(), 128);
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
    let before = pixels.clone();
    assert!(ui.complete_application_set(AppId::Notes, request, scene_set(2, "B"), None, 1010));
    assert_eq!(
        ui.application_stats().local,
        1,
        "bit127 must produce a local content update"
    );
    let (_, counts) = allocations::measure(|| cpu.render(&mut pixels, &mut ui, &shell, 1020));
    assert_eq!(counts, allocations::Counts::default());
    assert_ne!(before, pixels, "fourth-chunk text must reach the renderer");
    let regional = pixels.clone();
    ui.invalidate();
    cpu.render(&mut pixels, &mut ui, &shell, 1020);
    assert_eq!(
        regional, pixels,
        "regional update agrees with a complete reconstruction"
    );
    let retained = ui.retained_presentation_bytes();
    ui.revoke_private_content(1100);
    assert!(ui.application_targets(1101).next().is_none());
    assert!(ui.retained_presentation_bytes() < retained);
    assert!(!ui.complete_application_set(AppId::Notes, request, scene_set(3, "late"), None, 1102));
}
fn canvas_set(generation: u64, revision: u32) -> SceneSet {
    let mut s = AppScene {
        viewport: Some(ViewportMetrics {
            revision,
            ..ViewportMetrics::legacy()
        }),
        ..AppScene::default()
    };
    s.nodes[0] = Some(Node {
        id: 50,
        kind: NodeKind::Canvas,
        x: 0,
        y: 0,
        width: 480,
        height: 600,
        text: Text::EMPTY,
        value: 0,
    });
    s.nodes[1] = Some(Node {
        id: 51,
        kind: NodeKind::Button,
        x: 20,
        y: 20,
        width: 64,
        height: 64,
        text: Text::literal("+"),
        value: 0,
    });
    SceneSet::from_segments(generation, [s]).unwrap()
}
#[test]
fn canvas_captures_coalesced_pointer_samples_but_toolbar_actions_still_win() {
    let (shell, mut ui, request) = fixture();
    assert!(ui.complete_application_set(AppId::Notes, request, canvas_set(7, 1), None, 1));
    let area = ui.application_layout();
    let (x, y) = (area.content.x + 200, area.content.y + 200);
    let (_, counts) = allocations::measure(|| {
        ui.pointer(x, y, Phase::Down, &shell, 1000);
        for step in 1..20 {
            ui.pointer(x + step, y + step, Phase::Move, &shell, 1000 + step as u64);
        }
        ui.pointer(x + 20, y + 20, Phase::Up, &shell, 1020);
    });
    assert_eq!(counts, allocations::Counts::default());
    let events: Vec<_> = std::iter::from_fn(|| ui.take_application_event()).collect();
    assert_eq!(events.len(), 3);
    let samples: Vec<_> = events
        .iter()
        .map(|(id, event)| {
            assert_eq!(*id, AppId::Notes);
            let AppEvent::Pointer(s) = event else {
                panic!("pointer")
            };
            *s
        })
        .collect();
    assert_eq!(
        samples.iter().map(|s| s.phase).collect::<Vec<_>>(),
        vec![PointerPhase::Down, PointerPhase::Move, PointerPhase::Up]
    );
    assert_eq!((samples[0].x, samples[0].y), (200, 200));
    assert_eq!((samples[2].x, samples[2].y), (220, 220));
    assert!(
        samples
            .iter()
            .all(|s| s.node == 50 && s.scene_generation == 7 && s.viewport_revision == 1)
    );
    let toolbar = ui.application_target(51, 1100).unwrap();
    let (x, y) = (toolbar.x + 32, toolbar.y + 32);
    ui.pointer(x, y, Phase::Down, &shell, 1100);
    assert_eq!(
        ui.pointer(x, y, Phase::Up, &shell, 1120),
        Some(Effect::AppEvent(AppId::Notes, AppEvent::Activate(51)))
    );
    assert!(ui.take_application_event().is_none());
}
#[test]
fn replacing_a_canvas_viewport_cancels_before_release_and_lock_destroys_pending_samples() {
    let (shell, mut ui, request) = fixture();
    assert!(ui.complete_application_set(AppId::Notes, request, canvas_set(7, 1), None, 1));
    let area = ui.application_layout();
    let (x, y) = (area.content.x + 200, area.content.y + 200);
    ui.pointer(x, y, Phase::Down, &shell, 1000);
    assert!(matches!(
        ui.take_application_event(),
        Some((_, AppEvent::Pointer(_)))
    ));
    assert!(ui.complete_application_set(AppId::Notes, request, canvas_set(8, 2), None, 1001));
    assert!(
        matches!(ui.take_application_event(),Some((_,AppEvent::Pointer(s))) if s.phase==PointerPhase::Cancel&&s.scene_generation==7&&s.viewport_revision==1)
    );
    ui.pointer(x, y, Phase::Up, &shell, 1002);
    assert!(ui.take_application_event().is_none());
    ui.pointer(x, y, Phase::Down, &shell, 1100);
    ui.revoke_private_content(1101);
    assert!(ui.take_application_event().is_none());
    assert!(!ui.complete_application_set(AppId::Notes, request, canvas_set(9, 3), None, 1102));
}
#[test]
fn prepared_assembler_performs_begin_copy_commit_without_any_allocation() {
    use gen_app_contract::scene::segmented::{Assembler, Begin, Owner, Segment};
    let owner = Owner {
        application: AppId::Notes,
        instance: 12,
        epoch: 42,
    };
    let mut assembler = Assembler::new(owner);
    let source = scene_set(1, "A");
    let mut chunks = source.chunks();
    let first = *chunks.next().unwrap();
    let second = *chunks.next().unwrap();
    let (set, counts) = allocations::measure(|| {
        assembler
            .begin(
                owner,
                Begin {
                    generation: 1,
                    segments: 2,
                },
            )
            .unwrap();
        assembler
            .segment(
                owner,
                Segment {
                    generation: 1,
                    index: 0,
                },
                first,
            )
            .unwrap();
        assembler
            .segment(
                owner,
                Segment {
                    generation: 1,
                    index: 1,
                },
                second,
            )
            .unwrap();
        assembler.commit(owner, 1).unwrap()
    });
    assert_eq!(counts, allocations::Counts::default());
    assert_eq!(set.nodes().count(), 64);
    assert!(core::mem::size_of::<Assembler>() <= 128);
}
#[test]
fn prepared_scene_pool_publishes_to_the_real_ui_without_allocating_or_mutating_readers() {
    use gen_app_contract::AppError;
    use gen_app_contract::scene::segmented::{Begin, ScenePool};
    let (shell, mut ui, request) = fixture();
    let source = scene_set(11, "A");
    let mut pool = ScenePool::new().unwrap();
    assert!(pool.retained_bytes() >= 3 * 4 * core::mem::size_of::<AppScene>());
    let compose = |index: u8, out: &mut AppScene| {
        *out = *source.chunks().nth(usize::from(index)).unwrap();
        Ok(())
    };
    let a = pool
        .publish(
            Begin {
                generation: 11,
                segments: 4,
            },
            compose,
        )
        .unwrap();
    let b = pool
        .publish(
            Begin {
                generation: 11,
                segments: 4,
            },
            compose,
        )
        .unwrap();
    let c = pool
        .publish(
            Begin {
                generation: 11,
                segments: 4,
            },
            compose,
        )
        .unwrap();
    assert!(matches!(
        pool.publish(
            Begin {
                generation: 11,
                segments: 4
            },
            compose
        ),
        Err(AppError::Busy)
    ));
    assert_eq!(pool.clear(), Err(AppError::Busy));
    assert_eq!(a.nodes().count(), 128);
    drop(b);
    drop(c);
    assert!(ui.complete_application_shared(AppId::Notes, request, a, None, 1));
    let mut pixels = vec![0; PIXELS];
    let mut memory = vec![0; CACHE_PIXELS];
    let mut cpu = Renderer::new(&mut memory).unwrap();
    cpu.render(&mut pixels, &mut ui, &shell, 1000);
    let (_, counts) = allocations::measure(|| {
        for pose in 0..24 {
            let set = pool
                .publish(
                    Begin {
                        generation: 11,
                        segments: 4,
                    },
                    |index, out| {
                        compose(index, out)?;
                        if index == 3 {
                            out.nodes[31].as_mut().unwrap().text =
                                Text::literal(if pose % 2 == 0 { "B" } else { "C" });
                        }
                        Ok(())
                    },
                )
                .unwrap();
            assert!(ui.complete_application_shared(AppId::Notes, request, set, None, 1001 + pose));
            cpu.render(&mut pixels, &mut ui, &shell, 1001 + pose);
        }
    });
    assert_eq!(
        counts,
        allocations::Counts::default(),
        "publication + all host caches + CPU frame reuse prepared ownership"
    );
    ui.revoke_private_content(1100);
    assert_eq!(pool.clear(), Ok(()));
    let invalid = pool.publish(
        Begin {
            generation: 12,
            segments: 4,
        },
        |index, out| {
            compose(index, out)?;
            if index == 3 {
                out.nodes[31].as_mut().unwrap().id = 1;
            }
            Ok(())
        },
    );
    assert!(matches!(invalid, Err(AppError::Invalid)));
    let fresh = pool
        .publish(
            Begin {
                generation: 12,
                segments: 1,
            },
            |_, out| {
                out.viewport = source.first().viewport;
                out.nodes[0] = source.first().nodes[0];
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(
        fresh.nodes().count(),
        1,
        "unused prepared chunks are erased, never exposed"
    );
}
#[test]
fn continuous_canvas_keeps_the_down_generation_across_poses_but_strict_capture_still_cancels() {
    fn continuous(generation: u64) -> SceneSet {
        let base = canvas_set(generation, 1);
        let mut scene = *base.first();
        scene.nodes[0].as_mut().unwrap().value |= Node::CONTINUOUS_CAPTURE;
        SceneSet::from_segments(generation, [scene]).unwrap()
    }
    let (shell, mut ui, request) = fixture();
    assert!(ui.complete_application_set(AppId::Notes, request, continuous(7), None, 1));
    let area = ui.application_layout();
    let (x, y) = (area.content.x + 200, area.content.y + 200);
    ui.pointer(x, y, Phase::Down, &shell, 1000);
    assert!(
        matches!(ui.take_application_event(),Some((_,AppEvent::Pointer(p)))if p.phase==PointerPhase::Down&&p.scene_generation==7)
    );
    assert!(ui.complete_application_set(AppId::Notes, request, continuous(8), None, 1001));
    assert!(ui.take_application_event().is_none());
    ui.pointer(x + 40, y + 40, Phase::Move, &shell, 1002);
    assert!(
        matches!(ui.take_application_event(),Some((_,AppEvent::Pointer(p)))if p.phase==PointerPhase::Move&&p.scene_generation==7)
    );
    assert!(ui.complete_application_set(AppId::Notes, request, continuous(9), None, 1003));
    ui.pointer(x + 60, y + 60, Phase::Up, &shell, 1004);
    assert!(
        matches!(ui.take_application_event(),Some((_,AppEvent::Pointer(p)))if p.phase==PointerPhase::Up&&p.scene_generation==7)
    );
    ui.pointer(x, y, Phase::Down, &shell, 1010);
    ui.take_application_event();
    assert!(ui.complete_application_set(AppId::Notes, request, canvas_set(10, 1), None, 1011));
    assert!(
        matches!(ui.take_application_event(),Some((_,AppEvent::Pointer(p)))if p.phase==PointerPhase::Cancel)
    );
    ui.pointer(x, y, Phase::Down, &shell, 1020);
    ui.take_application_event();
    assert!(ui.complete_application_set(AppId::Notes, request, canvas_set(11, 1), None, 1021));
    assert!(
        matches!(ui.take_application_event(),Some((_,AppEvent::Pointer(p)))if p.phase==PointerPhase::Cancel&&p.scene_generation==10)
    );
}
#[test]
fn pending_ui_moves_preserve_an_excursion_before_returning_to_the_down_point() {
    let (shell, mut ui, request) = fixture();
    assert!(ui.complete_application_set(AppId::Notes, request, canvas_set(7, 1), None, 1));
    let area = ui.application_layout();
    let (x, y) = (area.content.x + 200, area.content.y + 200);
    ui.pointer(x, y, Phase::Down, &shell, 1000);
    ui.pointer(x + 40, y, Phase::Move, &shell, 1001);
    ui.pointer(x, y, Phase::Move, &shell, 1002);
    ui.pointer(x, y, Phase::Up, &shell, 1003);
    let events: Vec<_> = std::iter::from_fn(|| ui.take_application_event()).collect();
    assert_eq!(events.len(), 4);
    assert!(matches!(events[1],(_,AppEvent::Pointer(p)) if p.x==240&&p.phase==PointerPhase::Move));
    assert!(matches!(events[3],(_,AppEvent::Pointer(p)) if p.phase==PointerPhase::Up));
}
#[test]
fn input_queue_rejection_retires_local_capture_and_never_activates_on_release() {
    let (shell, mut ui, request) = fixture();
    assert!(ui.complete_application_set(AppId::Notes, request, canvas_set(7, 1), None, 1));
    let area = ui.application_layout();
    let (x, y) = (area.content.x + 200, area.content.y + 200);
    ui.pointer(x, y, Phase::Down, &shell, 1000);
    let Some((_, AppEvent::Pointer(p))) = ui.take_application_event() else {
        panic!()
    };
    ui.reject_application_pointer(AppId::Notes, p);
    assert!(ui.pointer(x + 20, y, Phase::Move, &shell, 1001).is_none());
    assert!(ui.pointer(x, y, Phase::Up, &shell, 1002).is_none());
    assert!(ui.take_application_event().is_none());
}
#[test]
fn text_fields_past_the_first_segment_keep_entered_values_until_the_authoritative_reply_without_allocating()
 {
    fn fields(generation: u64, a: &str, b: &str) -> SceneSet {
        let base = scene_set(generation, "·");
        SceneSet::from_segments(
            generation,
            base.chunks().map(|part| {
                let mut part = *part;
                for (id, text, y) in [(65, a, 200), (128, b, 300)] {
                    if let Some(field) = part.nodes.iter_mut().flatten().find(|n| n.id == id) {
                        *field = Node {
                            id,
                            kind: NodeKind::TextInput,
                            x: 10,
                            y,
                            width: 220,
                            height: 48,
                            text: Text::new(text).unwrap(),
                            value: 0,
                        };
                    }
                }
                part
            }),
        )
        .unwrap()
    }
    let (shell, mut ui, request) = fixture();
    assert!(ui.complete_application_set(AppId::Notes, request, fields(1, "A", "B"), None, 1));
    let (_, counts) = allocations::measure(|| {
        ui.activate(Action::FocusApplication(65), 1000);
        assert!(matches!(
            ui.activate(Action::Character('1'), 1001),
            Some(Effect::AppEvent(_, AppEvent::TextChanged(65, _)))
        ));
        ui.key(gen_hal::KeyCode::Enter, 1002);
        assert_eq!(ui.application_input_value(65), Some("A1"));
        ui.activate(Action::FocusApplication(128), 1003);
        ui.activate(Action::Character('2'), 1004);
        ui.key(gen_hal::KeyCode::Enter, 1005);
        assert_eq!(ui.application_input_value(65), Some("A1"));
        assert_eq!(ui.application_input_value(128), Some("B2"));
    });
    assert_eq!(counts, allocations::Counts::default());
    let mut pixels = vec![0; PIXELS];
    let mut memory = vec![0; CACHE_PIXELS];
    let mut cpu = Renderer::new(&mut memory).unwrap();
    cpu.render(&mut pixels, &mut ui, &shell, 1200);
    let optimistic = pixels.clone();
    assert!(ui.complete_application_set(AppId::Notes, request, fields(2, "A1", "B2"), None, 1201));
    cpu.render(&mut pixels, &mut ui, &shell, 1201);
    assert_eq!(
        pixels, optimistic,
        "acknowledgement has the same glyphs after Enter"
    );
    ui.activate(Action::FocusApplication(128), 1300);
    ui.activate(Action::Character('x'), 1301);
    ui.key(gen_hal::KeyCode::Enter, 1302);
    assert_eq!(ui.application_input_value(128), Some("B2x"));
    assert!(ui.complete_application_set(AppId::Notes, request, fields(3, "A1", "B2"), None, 1303));
    assert_eq!(
        ui.application_input_value(128),
        Some("B2"),
        "an authoritative rejection replaces the optimistic value"
    );
    ui.revoke_private_content(1304);
    assert!(ui.application_input_value(65).is_none());
    assert!(ui.application_input_value(128).is_none());
}
