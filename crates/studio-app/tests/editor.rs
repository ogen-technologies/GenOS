#[path = "../../ui/tests/support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_app_contract::{
    AppId, Permissions, Resource, Text,
    scene::{
        AppEvent, AppScene, ViewportMetrics,
        segmented::{PointerPhase, PointerSample, SceneSet},
    },
};
use gen_studio::*;
use gen_studio_app::{radial::Level, *};
fn project() -> Project {
    Project::new([9; 32], "org.test.editor", "Mon application").unwrap()
}
fn editor() -> Editor {
    Editor::new_with_epoch(Workspace::new(project()).unwrap(), 7).unwrap()
}
fn metrics(width: u16, height: u16) -> ViewportMetrics {
    ViewportMetrics {
        width,
        height,
        revision: 1,
        ..ViewportMetrics::legacy()
    }
}
fn set(editor: &Editor) -> SceneSet {
    let mut first = AppScene::default();
    let begin = editor.publication(&mut first).unwrap();
    SceneSet::from_segments(
        begin.generation,
        (0..begin.segments).map(|index| {
            let mut scene = AppScene::default();
            editor.compose_segment(index, &mut scene).unwrap();
            scene
        }),
    )
    .unwrap()
}
fn ticket(effects: Vec<Effect>) -> Ticket {
    effects
        .into_iter()
        .find_map(|effect| {
            if let Effect::Operation { ticket, .. } = effect {
                Some(ticket)
            } else {
                None
            }
        })
        .unwrap()
}
#[test]
fn revision_checked_edits_drafts_and_undo_redo_share_one_atomic_workspace() {
    let mut e = editor();
    assert_eq!(e.intent(Intent::Add(Component::Text)), Err(Error::Denied));
    e.intent(Intent::ToggleEdit).unwrap();
    let effects = e.intent(Intent::Add(Component::Text)).unwrap();
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Changed { revision: 2, .. }))
    );
    let id = e.selected().unwrap();
    assert_eq!(e.workspace().project().nodes.len(), 2);
    e.handle(AppEvent::TextChanged(
        LABEL_FIELD,
        Text::literal("Titre privé"),
    ))
    .unwrap();
    assert_ne!(
        e.workspace().project().nodes[1].label.as_str(),
        "Titre privé"
    );
    e.intent(Intent::ApplyProperties).unwrap();
    assert_eq!(
        e.workspace().project().nodes[1].label.as_str(),
        "Titre privé"
    );
    let before = e.workspace().project().revision;
    assert_eq!(
        e.apply_commands(before - 1, &[Command::Remove(id)]),
        Err(Error::Stale)
    );
    assert_eq!(e.workspace().project().revision, before);
    e.intent(Intent::Duplicate).unwrap();
    let duplicate = e.selected().unwrap();
    assert_ne!(id, duplicate);
    e.intent(Intent::Delete).unwrap();
    assert_eq!(e.workspace().project().nodes.len(), 2);
    e.intent(Intent::Undo).unwrap();
    assert_eq!(e.workspace().project().nodes.len(), 3);
    e.intent(Intent::Redo).unwrap();
    assert_eq!(e.workspace().project().nodes.len(), 2);
}
#[test]
fn native_composition_is_bounded_and_allocation_free_for_both_hands_and_motion_preferences() {
    for (width, height) in [(320, 320), (320, 640), (480, 800), (960, 640), (1600, 1000)] {
        for hand in [Hand::Left, Hand::Right] {
            for reduced in [false, true] {
                let mut e = editor();
                e.configure(metrics(width, height), hand, reduced, 7)
                    .unwrap();
                e.intent(Intent::ToggleEdit).unwrap();
                for _ in 0..6 {
                    e.intent(Intent::Add(Component::Text)).unwrap();
                }
                for segmented in [false, true] {
                    e.set_segmented(segmented).unwrap();
                    for panel in [Panel::Canvas, Panel::Tree, Panel::Properties] {
                        e.intent(Intent::Panel(panel)).unwrap();
                        let mut scene = AppScene::default();
                        let (_, counts) = allocations::measure(|| {
                            if segmented {
                                let begin = e.publication(&mut scene).unwrap();
                                for index in 0..begin.segments {
                                    e.compose_segment(index, &mut scene).unwrap();
                                    scene.validate().unwrap();
                                }
                            } else {
                                e.compose(&mut scene).unwrap();
                                scene.validate().unwrap();
                            }
                        });
                        assert_eq!(counts, allocations::Counts::default());
                    }
                    e.intent(Intent::Menu(Level::Root)).unwrap();
                    let _ = set(&e);
                    e.intent(Intent::CloseMenu).unwrap();
                }
            }
        }
    }
}
#[test]
fn canvas_moves_keep_capture_generation_stable_and_commit_only_once_on_release() {
    let mut p = project();
    p.nodes[0].component = Component::Container(Layout::Canvas);
    p.serial = 4;
    p.nodes.push(Node {
        id: Id(4),
        parent: Some(Id(2)),
        placement: Placement::Absolute {
            x: 20,
            y: 30,
            width: 80,
            height: 44,
            layer: 0,
        },
        component: Component::Button,
        label: Text::literal("Déplacer"),
        properties: vec![],
        action: None,
    });
    let mut e = Editor::new_with_epoch(Workspace::new(p).unwrap(), 7).unwrap();
    e.configure(metrics(320, 640), Hand::Right, false, 7)
        .unwrap();
    e.intent(Intent::ToggleEdit).unwrap();
    let r = e.layout().canvas;
    let generation = e.generation();
    let revision = e.workspace().project().revision;
    let sample = |phase, x, y, timestamp| PointerSample {
        node: CANVAS_NODE,
        pointer: 0,
        phase,
        x,
        y,
        timestamp,
        viewport_revision: 1,
        scene_generation: generation,
    };
    let (_, counts) = allocations::measure(|| {
        e.pointer(sample(
            PointerPhase::Down,
            i32::from(r.x) + 25,
            i32::from(r.y) + 35,
            10,
        ))
        .unwrap();
        for delta in 1..40 {
            e.pointer(sample(
                PointerPhase::Move,
                i32::from(r.x) + 25 + delta,
                i32::from(r.y) + 35 + delta,
                10 + delta as u64,
            ))
            .unwrap();
            let mut scene = AppScene::default();
            e.compose(&mut scene).unwrap();
        }
    });
    assert_eq!(counts, allocations::Counts::default());
    assert_eq!(e.generation(), generation);
    assert_eq!(e.workspace().project().revision, revision);
    e.pointer(sample(
        PointerPhase::Up,
        i32::from(r.x) + 65,
        i32::from(r.y) + 75,
        60,
    ))
    .unwrap();
    assert_eq!(e.workspace().project().revision, revision + 1);
    assert!(e.generation() > generation);
    assert!(matches!(
        e.workspace().project().nodes[1].placement,
        Placement::Absolute { x: 60, y: 70, .. }
    ));
    assert_eq!(
        e.pointer(sample(
            PointerPhase::Down,
            i32::from(r.x) + 25,
            i32::from(r.y) + 35,
            70
        )),
        Err(Error::Stale)
    );
}
#[test]
fn review_is_exact_visible_paginated_and_never_installs_on_queue_admission() {
    let mut e = editor();
    let build = ticket(e.intent(Intent::Operation(Operation::Build)).unwrap());
    assert_eq!(e.complete(build, Ok(Outcome::Saved)), Err(Error::Invalid));
    assert_ne!(e.status(), Status::Installed);
    let artifact = Artifact {
        digest: [31; 32],
        revision: 1,
    };
    e.complete(build, Ok(Outcome::Built(artifact))).unwrap();
    let review = ticket(
        e.intent(Intent::Operation(Operation::ReviewInstall))
            .unwrap(),
    );
    let info = ReviewInfo {
        artifact,
        application: AppId::Notes,
        label: Text::literal("Mon application"),
        bundle: Text::literal("org.test.editor"),
        version: 2,
        publisher: [27; 32],
        permissions: Permissions::NONE
            .with(Resource::Internet)
            .with(Resource::Notifications),
        trusted_publisher: false,
    };
    e.set_review_info(info).unwrap();
    e.complete(
        review,
        Ok(Outcome::Reviewed {
            artifact,
            review: [42; 32],
        }),
    )
    .unwrap();
    assert_eq!(
        e.intent(Intent::Operation(Operation::Install)),
        Err(Error::Denied)
    );
    let mut saw_fingerprint = false;
    let mut saw_access = false;
    for _ in 0..16 {
        let scenes = set(&e);
        saw_fingerprint |= scenes
            .nodes()
            .any(|n| n.text.as_str().starts_with("1b1b1b"));
        saw_access |= scenes.nodes().any(|n| n.text.as_str() == "NOTIFICATIONS");
        if scenes.nodes().any(|n| n.id == 37) {
            assert!(
                scenes
                    .nodes()
                    .any(|n| n.text.as_str() == "Autoriser cet éditeur et installer")
            );
            break;
        }
        e.intent(Intent::PageNodes(1)).unwrap();
    }
    assert!(saw_fingerprint && saw_access);
    let install = ticket(e.intent(Intent::Operation(Operation::Install)).unwrap());
    assert_eq!(e.status(), Status::Pending(Operation::Install));
    assert!(e.handle(AppEvent::Back).unwrap().is_empty());
    assert_eq!(e.pending(), Some(install));
    assert_eq!(e.status(), Status::Pending(Operation::Install));
    assert_eq!(
        e.complete(
            install,
            Ok(Outcome::Installed {
                artifact,
                application: AppId::Contacts,
                version: 2
            })
        ),
        Err(Error::Invalid)
    );
    e.complete(
        install,
        Ok(Outcome::Installed {
            artifact,
            application: AppId::Notes,
            version: 2,
        }),
    )
    .unwrap();
    assert_eq!(e.status(), Status::Installed);
    assert_eq!(
        e.complete(
            install,
            Ok(Outcome::Installed {
                artifact,
                application: AppId::Notes,
                version: 2
            })
        ),
        Err(Error::Stale)
    );
}
#[test]
fn preview_uses_the_shared_projection_and_never_claims_online_before_admission() {
    let mut e = editor();
    e.intent(Intent::ToggleEdit).unwrap();
    e.intent(Intent::Add(Component::Text)).unwrap();
    e.intent(Intent::PreviewReadOnly).unwrap();
    assert_eq!(e.preview_access(), PreviewAccess::Requested);
    let first = set(&e);
    assert!(first.first().title.as_str().contains("en attente"));
    let viewport = e.viewport();
    let (_, preview) = e.preview_context().unwrap();
    let mut actual = AppScene::default();
    preview.compose_segment(&mut actual, viewport, 0).unwrap();
    assert_eq!(first.first().nodes, actual.nodes);
    e.set_preview_online(true).unwrap();
    assert_eq!(e.preview_access(), PreviewAccess::ReadOnly);
    let effects = e.handle(AppEvent::Suspend).unwrap();
    assert!(effects.contains(&Effect::PreviewOnline(false)));
    assert!(effects.contains(&Effect::StopPreview));
    let scene = set(&e);
    assert!(scene.nodes().all(|n| !n.text.as_str().contains("Texte")));
    assert_eq!(e.intent(Intent::Add(Component::Text)), Err(Error::Denied));
}
#[test]
fn radial_geometry_has_three_levels_and_is_inside_small_and_large_viewports() {
    for (width, height) in [(320, 320), (320, 640), (1600, 1000)] {
        for hand in [Hand::Left, Hand::Right] {
            let mut menu = radial::Menu::new();
            for level in [
                Level::Root,
                Level::Add,
                Level::Containers,
                Level::Edit,
                Level::Project,
                Level::Preview,
            ] {
                menu.show(level, hand);
                let geometry = menu.geometry(width, height, hand);
                for r in geometry.actions {
                    assert!(r.x + r.w <= width && r.y + r.h <= height);
                    assert!(r.w >= 44 && r.h >= 44);
                }
                menu.focus(1);
                assert!(menu.selected(true).is_some() || menu.level() == Some(Level::Containers));
            }
        }
    }
}
#[test]
fn background_long_press_opens_tools_without_moving_the_root_or_allocating_on_track() {
    let mut e = editor();
    e.intent(Intent::ToggleEdit).unwrap();
    let r = e.layout().canvas;
    let generation = e.generation();
    let sample = |phase, timestamp| PointerSample {
        node: CANVAS_NODE,
        pointer: 0,
        phase,
        x: i32::from(r.x) + 60,
        y: i32::from(r.y) + 60,
        timestamp,
        viewport_revision: 1,
        scene_generation: generation,
    };
    let (_, counts) = allocations::measure(|| {
        e.pointer(sample(PointerPhase::Down, 10)).unwrap();
        e.pointer(sample(PointerPhase::Move, 400)).unwrap();
    });
    assert_eq!(counts, allocations::Counts::default());
    e.pointer(sample(PointerPhase::Up, 510)).unwrap();
    assert_eq!(e.workspace().project().revision, 1);
    assert!(set(&e).nodes().any(|n| n.id == RADIAL_NODE));
}
#[test]
fn native_input_and_toggle_creation_include_real_typed_memory_in_the_same_revision() {
    let mut e = editor();
    e.intent(Intent::ToggleEdit).unwrap();
    e.intent(Intent::Add(Component::Input)).unwrap();
    assert_eq!(e.workspace().project().revision, 2);
    e.intent(Intent::Add(Component::Toggle)).unwrap();
    assert_eq!(e.workspace().project().revision, 3);
    let p = e.workspace().project();
    assert_eq!(p.memories.len(), 2);
    assert_eq!(p.memories[0].kind, ValueType::Text);
    assert_eq!(p.memories[1].kind, ValueType::Boolean);
    validate::project(p).unwrap();
    e.intent(Intent::Preview).unwrap();
    let scene = set(&e);
    assert!(
        scene
            .nodes()
            .any(|n| n.kind == gen_app_contract::scene::NodeKind::Field)
    );
}
#[test]
fn editor_resize_reuses_geometry_and_user_refusals_preserve_the_active_document() {
    let mut e = editor();
    e.set_segmented(true).unwrap();
    e.intent(Intent::ToggleEdit).unwrap();
    e.intent(Intent::Add(Component::Text)).unwrap();
    let revision = e.workspace().project().revision;
    let (_, counts) = allocations::measure(|| {
        for width in (320..1200).step_by(32) {
            e.configure(metrics(width, 640), Hand::Right, false, 7)
                .unwrap();
        }
    });
    assert_eq!(counts, allocations::Counts::default());
    assert_eq!(e.workspace().project().revision, revision);
    e.intent(Intent::Data(data::Intent::Section(
        data::Section::Connections,
    )))
    .unwrap();
    e.intent(Intent::Data(data::Intent::New)).unwrap();
    assert!(e.handle(AppEvent::Activate(4002)).unwrap().is_empty());
    assert_eq!(e.workspace().project().revision, revision);
    let mut scene = AppScene::default();
    e.compose_segment(0, &mut scene).unwrap();
    assert!(
        scene
            .nodes
            .iter()
            .flatten()
            .any(|node| node.text.as_str().contains("Configuration non valide"))
            || set(&e)
                .nodes()
                .any(|node| node.text.as_str().contains("Configuration non valide"))
    );
    assert!(core::mem::size_of::<Editor>() <= 4096);
    eprintln!("studio_editor_bytes={}", core::mem::size_of::<Editor>());
}

#[test]
fn desktop_properties_commands_work_while_canvas_panel_remains_selected() {
    let mut e = editor();
    e.configure(metrics(1248, 580), Hand::Right, false, 7)
        .unwrap();
    e.intent(Intent::ToggleEdit).unwrap();
    e.intent(Intent::Add(Component::Text)).unwrap();
    let selected = e.selected().unwrap();
    e.intent(Intent::Panel(Panel::Canvas)).unwrap();
    assert!(set(&e).nodes().any(|node| node.id == 36));
    let revision = e.workspace().project().revision;
    e.handle(AppEvent::Activate(36)).unwrap();
    assert!(set(&e).nodes().any(|node| node.id == CONTENT_FIELD));
    e.handle(AppEvent::TextChanged(
        CONTENT_FIELD,
        Text::literal("Native content"),
    ))
    .unwrap();
    assert_eq!(
        e.workspace().project().revision,
        revision,
        "typing is still an explicit draft"
    );
    let effects = e.handle(AppEvent::Activate(34)).unwrap();
    assert!(effects.iter().any(
        |effect| matches!(effect, Effect::Changed { revision: next, .. } if *next == revision + 1)
    ));
    let content = e
        .workspace()
        .project()
        .nodes
        .iter()
        .find(|node| node.id == selected)
        .unwrap()
        .properties
        .iter()
        .find_map(|(property, value)| match (property, value) {
            (Property::Content, Binding::Constant(Value::Text(text))) => Some(text.as_str()),
            _ => None,
        });
    assert_eq!(content, Some("Native content"));
    e.handle(AppEvent::Activate(35)).unwrap();
    assert!(set(&e).nodes().any(|node| node.id == LABEL_FIELD));
}
