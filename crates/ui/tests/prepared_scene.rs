use gen_graphics::{Command, ImageId, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_ui::{Action, Modal, Phase, Screen, UiState, gpu_scene::SceneRenderer};

#[test]
fn settings_sheet_preparations_follow_content_class_profile_and_refraction_changes() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    ui.navigate(Screen::Settings, 0);
    let mut renderer = SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let public = renderer
        .prepare(&mut SceneFrame::new(&mut arena, 1), &mut ui, &shell, 500, 4)
        .unwrap();
    ui.open(Modal::DataSharing, 600);
    assert!(!public.current(&ui, &shell, 1, 4));
    let mut frame = SceneFrame::new(&mut arena, 1);
    let composed = renderer
        .prepare(&mut frame, &mut ui, &shell, 1000, 4)
        .unwrap();
    assert!(composed.current(&ui, &shell, 1, 4));
    assert!(
        frame
            .commands()
            .unwrap()
            .iter()
            .any(|c| matches!(c, Command::Draw(d)
        if d.primitive == gen_graphics::Primitive::Glass
            && d.image == ImageId::SCENE && d.parameters[5] & 255 == 255))
    );
    composed.commit(&mut renderer, &mut ui);
    for action in [
        Action::Refraction(0),
        Action::GraphicsMode(gen_system::graphics::Mode::Low),
        Action::GraphicsMode(gen_system::graphics::Mode::Maximum),
        Action::Contrast,
    ] {
        let pending = renderer
            .prepare(
                &mut SceneFrame::new(&mut arena, 1),
                &mut ui,
                &shell,
                1100,
                4,
            )
            .unwrap();
        ui.activate(action, 1100);
        assert!(!pending.current(&ui, &shell, 1, 4));
    }
}

#[test]
fn busy_and_cancelled_preparations_do_not_commit_caches_or_private_erasure() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut renderer = SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut arena, 1);
    let discarded = renderer
        .prepare(&mut frame, &mut ui, &shell, 1000, 4)
        .unwrap();
    assert!(discarded.current(&ui, &shell, 1, 4));
    assert_eq!(renderer.frames, 0);
    assert_eq!(renderer.blurs, 0);
    // Discarded without a commit, like a Busy submission.
    let mut frame = SceneFrame::new(&mut arena, 1);
    let accepted = renderer
        .prepare(&mut frame, &mut ui, &shell, 1000, 4)
        .unwrap();
    assert!(frame.commands().unwrap().iter().any(|c| matches!(
        c,
        Command::Blur {
            target: ImageId::FROST,
            ..
        }
    )));
    accepted.commit(&mut renderer, &mut ui);
    assert_eq!(renderer.blurs, 1);
    ui.open_power_menu(1100);
    for _ in 0..2 {
        let mut frame = SceneFrame::new(&mut arena, 1);
        let _pending = renderer
            .prepare(&mut frame, &mut ui, &shell, 1120, 4)
            .unwrap();
        for image in [
            ImageId::SCENE,
            ImageId::MODAL,
            ImageId::BLUR_SCRATCH,
            ImageId(12),
        ] {
            assert!(frame.commands().unwrap().contains(&Command::Begin {
                target: image,
                clear: 0
            }));
        }
        assert!(!frame.commands().unwrap().iter().any(|c| matches!(
            c,
            Command::Blur {
                target: ImageId::FROST,
                ..
            }
        )));
        assert_eq!(renderer.frames, 1);
        // GPU Busy: next try still owns every private erasure.
    }
}

#[test]
fn new_input_status_profile_and_security_reject_an_older_recording() {
    let shell = Shell::new();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    for change in 0..5 {
        let mut ui = UiState::new();
        let renderer = SceneRenderer::default();
        let prepared = renderer
            .prepare(
                &mut SceneFrame::new(&mut arena, 7),
                &mut ui,
                &shell,
                1000,
                4,
            )
            .unwrap();
        assert!(prepared.current(&ui, &shell, 7, 4));
        assert!(!prepared.current(&ui, &shell, 8, 4));
        assert!(!prepared.current(&ui, &shell, 7, 8));
        match change {
            0 => {
                ui.pointer_sample(240, 400, Phase::Down, &shell, 1010, 1020);
            }
            1 => {
                ui.open(Modal::Controls, 1020);
            }
            2 => {
                let mut status = ui.status();
                status.battery_percent = Some(42);
                ui.set_status(status);
            }
            3 => {
                ui.activate(
                    Action::GraphicsMode(gen_system::graphics::Mode::Balanced),
                    1020,
                );
            }
            _ => {
                ui.lock_prompt(1020);
            }
        }
        assert!(!prepared.current(&ui, &shell, 7, 4), "change={change}");
    }
}

#[test]
fn recording_can_be_reborrowed_without_repreparing_or_advancing_ui() {
    let shell = Shell::new();
    let mut ui = UiState::new();
    let mut renderer = SceneRenderer::default();
    let mut arena = vec![Command::EMPTY; MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut arena, 2);
    let prepared = renderer
        .prepare(&mut frame, &mut ui, &shell, 1000, 4)
        .unwrap();
    let expected = frame.commands().unwrap().to_vec();
    let frame = SceneFrame::recorded(&mut arena, prepared.commands, 2).unwrap();
    assert_eq!(frame.commands().unwrap(), expected);
    prepared.commit(&mut renderer, &mut ui);
    assert_eq!(renderer.frames, 1);
    assert!(SceneFrame::recorded(&mut arena[..2], 3, 2).is_err());
}
