use gen_app_contract::{
    AppId, Text,
    scene::{AppScene, Node, NodeKind},
};
use gen_graphics::{Command, ImageId, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_ui::{Action, Modal, UiState, gpu_scene::SceneRenderer};

#[test]
fn held_back_gesture_and_pending_parent_response_cannot_be_flattened_into_a_cached_child() {
    use gen_app_contract::scene::{Navigation, NavigationChange};
    let mut shell = Shell::new();
    shell
        .trusted_applications_mut()
        .trusted_policy_mut()
        .set_locked(false, 0)
        .unwrap();
    shell
        .trusted_applications_mut()
        .launch(AppId::Contacts, 0)
        .unwrap();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.open(Modal::Application(AppId::Contacts), 0);
    let root = AppScene {
        navigation: Navigation {
            route: 1,
            parent: 0,
            change: NavigationChange::Reset,
        },
        ..Default::default()
    };
    ui.show_application(AppId::Contacts, root, 500);
    let mut child = AppScene {
        navigation: Navigation {
            route: 2,
            parent: 1,
            change: NavigationChange::Push,
        },
        ..Default::default()
    };
    child.chrome.can_go_back = true;
    ui.show_application(AppId::Contacts, child, 1000);
    let mut gpu = SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    for _ in 0..2 {
        gpu.prepare(
            &mut SceneFrame::new(&mut arena, 1),
            &mut ui,
            &shell,
            1400,
            4,
        )
        .unwrap()
        .commit(&mut gpu, &mut ui);
    }
    assert_eq!(gpu.application_builds, 1);
    ui.pointer(8, 360, gen_ui::Phase::Down, &shell, 1500);
    ui.pointer(128, 360, gen_ui::Phase::Move, &shell, 1600);
    for now in [1600, 1601, 2200, 2201] {
        if now == 2200 {
            ui.pointer(140, 360, gen_ui::Phase::Up, &shell, 1660);
        }
        assert!(ui.native_navigation_style(now).is_some());
        let mut frame = SceneFrame::new(&mut arena, 1);
        let prepared = gpu.prepare(&mut frame, &mut ui, &shell, now, 4).unwrap();
        assert!(
            !frame
                .commands()
                .unwrap()
                .iter()
                .any(|c| matches!(c, Command::Draw(d) if d.image == ImageId::SCENE))
        );
        prepared.commit(&mut gpu, &mut ui);
        assert_eq!(gpu.application_builds, 1);
    }
}

#[test]
fn application_surface_is_transactional_and_never_shared_with_another_owner() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    ui.activate(Action::Launch(AppId::Notes), 0);
    let mut scene = AppScene::default();
    scene.nodes[0] = Some(Node {
        id: 1,
        kind: NodeKind::Field,
        x: 24,
        y: 40,
        width: 400,
        height: 80,
        text: Text::literal("Saisie"),
        value: 0,
    });
    ui.show_application(AppId::Notes, scene, 0);
    let mut renderer = SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    // First presentation uses the direct path and only nominates a source.
    let direct = {
        let mut frame = SceneFrame::new(&mut arena, 1);
        let prepared = renderer
            .prepare(&mut frame, &mut ui, &shell, 1000, 4)
            .unwrap();
        let commands = frame.commands().unwrap();
        let output = commands
            .iter()
            .rposition(|c| {
                matches!(
                    c,
                    Command::Begin {
                        target: ImageId::OUTPUT,
                        ..
                    }
                )
            })
            .unwrap();
        let direct = commands[output + 1..].to_vec();
        prepared.commit(&mut renderer, &mut ui);
        direct
    };
    for _ in 0..2 {
        let mut frame = SceneFrame::new(&mut arena, 1);
        let pending = renderer
            .prepare(&mut frame, &mut ui, &shell, 1000, 4)
            .unwrap();
        assert_eq!(renderer.application_builds, 0);
        assert!(pending.current(&ui, &shell, 1, 4));
        assert!(frame.commands().unwrap().contains(&Command::Begin {
            target: ImageId::SCENE,
            clear: 0
        }));
        let commands = frame.commands().unwrap();
        let source = commands
            .iter()
            .rposition(|c| {
                matches!(
                    c,
                    Command::Begin {
                        target: ImageId::SCENE,
                        ..
                    }
                )
            })
            .unwrap();
        let output = commands
            .iter()
            .rposition(|c| {
                matches!(
                    c,
                    Command::Begin {
                        target: ImageId::OUTPUT,
                        ..
                    }
                )
            })
            .unwrap();
        assert_eq!(
            &commands[source + 1..output],
            &direct[..output - source - 1],
            "retention preserves the exact body painter sequence"
        );
        // Discard as on Busy: no surface becomes valid before submission.
    }
    renderer
        .prepare(
            &mut SceneFrame::new(&mut arena, 1),
            &mut ui,
            &shell,
            1000,
            4,
        )
        .unwrap()
        .commit(&mut renderer, &mut ui);
    assert_eq!(renderer.application_builds, 1);
    let builds = ui.application_stats().text_builds;
    ui.show_application(AppId::Notes, scene, 1010);
    assert!(
        !ui.needs_frame(1010),
        "an identical settled scene must not wake rendering"
    );
    let mut frame = SceneFrame::new(&mut arena, 1);
    let prepared = renderer
        .prepare(&mut frame, &mut ui, &shell, 1010, 4)
        .unwrap();
    assert!(!frame.commands().unwrap().contains(&Command::Begin {
        target: ImageId::SCENE,
        clear: 0
    }));
    prepared.commit(&mut renderer, &mut ui);
    assert_eq!(renderer.application_reuses, 1);
    assert_eq!(ui.application_stats().text_builds, builds);
    ui.activate(Action::FocusApplication(1), 1020);
    renderer
        .prepare(
            &mut SceneFrame::new(&mut arena, 1),
            &mut ui,
            &shell,
            1500,
            4,
        )
        .unwrap()
        .commit(&mut renderer, &mut ui);
    renderer
        .prepare(
            &mut SceneFrame::new(&mut arena, 1),
            &mut ui,
            &shell,
            1500,
            4,
        )
        .unwrap()
        .commit(&mut renderer, &mut ui);
    assert_eq!(renderer.application_builds, 2);
    let mut frame = SceneFrame::new(&mut arena, 1);
    let pending = renderer
        .prepare(&mut frame, &mut ui, &shell, 1501, 4)
        .unwrap();
    ui.key(gen_hal::KeyCode::Character('x'), 1502);
    assert!(!pending.current(&ui, &shell, 1, 4));
    for modal in [Modal::Controls, Modal::Application(AppId::Notes)] {
        ui.open(modal, 2000);
        if matches!(modal, Modal::Application(_)) {
            renderer
                .prepare(
                    &mut SceneFrame::new(&mut arena, 1),
                    &mut ui,
                    &shell,
                    2600,
                    4,
                )
                .unwrap()
                .commit(&mut renderer, &mut ui);
        }
        let mut frame = SceneFrame::new(&mut arena, 1);
        renderer
            .prepare(&mut frame, &mut ui, &shell, 2600, 4)
            .unwrap()
            .commit(&mut renderer, &mut ui);
        assert!(frame.commands().unwrap().contains(&Command::Begin {
            target: ImageId::SCENE,
            clear: 0
        }));
    }
    ui.lock_prompt(3000);
    let mut frame = SceneFrame::new(&mut arena, 1);
    renderer
        .prepare(&mut frame, &mut ui, &shell, 3000, 4)
        .unwrap()
        .commit(&mut renderer, &mut ui);
    assert!(frame.commands().unwrap().contains(&Command::Begin {
        target: ImageId::SCENE,
        clear: 0
    }));
}
