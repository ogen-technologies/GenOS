use gen_app_contract::{
    scene::{AppScene, Node, NodeKind},
    tasks::TaskIntent,
    *,
};
use gen_graphics::{Command, ImageId, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_ui::{Action, Effect, Modal, Phase, Screen, UiState};
#[path = "support/task_entry.rs"]
mod task_entry;
fn setup() -> (Shell, UiState, AppId) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let id = AppId([22; 32]);
    shell
        .trusted_applications_mut()
        .activate_verified(
            id,
            [4; 32],
            AppManifest {
                target: None,
                bundle: Text::literal("org.test.tasks"),
                name: Text::literal("Test"),
                description: Text::EMPTY,
                version: 1,
                abi: 4,
                data_schema: 1,
                icon_color: 0x88ccbb,
                permissions: Permissions::NONE,
                fields: [None; FIELD_CAPACITY],
                integration: None,
            },
            [8; 32],
            0,
        )
        .unwrap();
    let mut ui = UiState::new();
    ui.sync_applications(&shell);
    (shell, ui, id)
}
fn render(ui: &mut UiState, shell: &Shell, now: u64) -> Vec<Command> {
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let mut frame = SceneFrame::new(&mut commands, 1);
    gen_ui::gpu_scene::SceneRenderer::default().render(&mut frame, ui, shell, now, 4);
    frame.commands().unwrap().to_vec()
}
fn open(ui: &mut UiState, id: AppId, now: u64) -> u64 {
    match ui.activate(task_entry::native_action(id), now) {
        Some(Effect::Task(TaskIntent::Open { request, .. })) => request,
        _ => panic!("task opening"),
    }
}
fn swipe(
    ui: &mut UiState,
    shell: &Shell,
    from: (i32, i32),
    to: (i32, i32),
    now: u64,
    duration: u64,
) -> Option<Effect> {
    ui.pointer(from.0, from.1, Phase::Down, shell, now);
    ui.pointer(to.0, to.1, Phase::Move, shell, now + duration / 2);
    ui.pointer(to.0, to.1, Phase::Up, shell, now + duration)
}

#[test]
fn task_responses_cannot_restore_closed_reopened_failed_or_locked_identities() {
    let (shell, mut ui, id) = setup();
    ui.activate(Action::ReducedMotion, 0);
    let first = open(&mut ui, id, 10);
    assert!(ui.complete_application(id, first, AppScene::default(), 20));
    assert_eq!(
        ui.activate(Action::CloseTask(id), 30),
        Some(Effect::Task(TaskIntent::Close(id)))
    );
    assert_eq!(ui.open_task_count(), 0);
    assert!(!ui.complete_application(id, first, AppScene::default(), 40));
    let second = open(&mut ui, id, 50);
    assert_ne!(first, second);
    assert!(!ui.complete_application(id, first, AppScene::default(), 60));
    ui.fail_application(id, first, 70);
    assert_eq!(
        ui.open_task_count(),
        1,
        "obsolete failures cannot remove a new request"
    );
    ui.fail_application(id, second, 80);
    assert_eq!(ui.open_task_count(), 0);
    assert!(!ui.complete_application(id, second, AppScene::default(), 90));
    let third = open(&mut ui, id, 100);
    ui.clear_private_view(110);
    assert_eq!(ui.open_task_count(), 0);
    assert!(!ui.complete_application(id, third, AppScene::default(), 120));
    render(&mut ui, &shell, 130);
}
#[test]
fn open_tasks_are_unique_mru_and_not_limited_by_the_four_resident_scenes() {
    let (shell, mut ui, extra) = setup();
    ui.activate(Action::ReducedMotion, 0);
    let ids = [
        AppId::Phone,
        AppId::Contacts,
        AppId::Camera,
        AppId::Messages,
        AppId::Notes,
        AppId::Atlas,
        extra,
    ];
    for (index, id) in ids.into_iter().enumerate() {
        let request = open(&mut ui, id, 100 + index as u64 * 10);
        assert!(ui.complete_application(id, request, AppScene::default(), 101 + index as u64 * 10));
    }
    assert!(ui.open_task_count() > RESIDENT_CAPACITY);
    assert_eq!(ui.open_task_count(), ids.len());
    ui.activate(Action::ResumeTask(AppId::Contacts), 300);
    assert_eq!(ui.open_task_count(), ids.len());
    assert_eq!(ui.open_task_app(0), Some(AppId::Contacts));
    assert_eq!(ui.open_task_app(1), Some(extra));
    let represented: Vec<_> = (0..ui.open_task_count())
        .map(|index| ui.open_task_app(index).unwrap())
        .collect();
    for id in ids {
        assert_eq!(represented.iter().filter(|app| **app == id).count(), 1);
    }
    ui.activate(Action::CloseTask(extra), 400);
    assert_eq!(ui.open_task_app(ui.open_task_count()), None);
    assert!(
        ui.open_task_bounds(extra, 400).is_none(),
        "closed tasks never become history"
    );
    render(&mut ui, &shell, 500);
}
#[test]
fn close_all_emits_only_individual_closes_for_represented_tasks() {
    let (mut shell, mut ui, extra) = setup();
    ui.activate(Action::ReducedMotion, 0);
    // An independently running service task has no launcher identity.
    let background = AppId::Camera;
    shell
        .trusted_applications_mut()
        .launch(background, 1)
        .unwrap();
    for (index, id) in [AppId::Notes, AppId::Contacts, extra]
        .into_iter()
        .enumerate()
    {
        open(&mut ui, id, 10 + index as u64);
    }
    ui.navigate(Screen::Home, 20);
    let mut effects = Vec::new();
    if let Some(effect) = ui.activate(Action::CloseTasks, 30) {
        effects.push(effect);
    }
    while let Some(effect) = ui.take_deferred_effect() {
        effects.push(effect);
    }
    assert_eq!(effects.len(), 3);
    for effect in &effects {
        let Effect::Task(TaskIntent::Close(id)) = effect else {
            panic!("only bounded individual closes: {effect:?}")
        };
        assert_ne!(*id, background);
    }
    assert_eq!(ui.open_task_count(), 0);
    assert_eq!(ui.modal(), None);
    assert!(shell.applications().get(background).unwrap().running());
    assert_eq!(ui.activate(Action::CloseTasks, 40), None);
    // A new opening cancels its still-deferred old close.
    open(&mut ui, AppId::Notes, 50);
    open(&mut ui, AppId::Contacts, 51);
    ui.navigate(Screen::Home, 52);
    assert_eq!(
        ui.activate(Action::CloseTasks, 53),
        Some(Effect::Task(TaskIntent::Close(AppId::Contacts)))
    );
    open(&mut ui, AppId::Notes, 54);
    assert_eq!(ui.take_deferred_effect(), None);
    assert_eq!(ui.open_task_count(), 1);
}
#[test]
fn stopped_or_uninstalled_instances_leave_open_tasks_and_reject_late_scenes() {
    let (mut shell, mut ui, id) = setup();
    ui.activate(Action::ReducedMotion, 0);
    let request = open(&mut ui, id, 10);
    let instance = shell.trusted_applications_mut().launch(id, 1).unwrap();
    assert!(ui.complete_application(id, request, AppScene::default(), 20));
    ui.sync_applications(&shell);
    shell
        .trusted_applications_mut()
        .stop(instance, false, 2)
        .unwrap();
    ui.sync_applications(&shell);
    assert_eq!(ui.open_task_count(), 0);
    assert_eq!(ui.modal(), None);
    assert!(!ui.complete_application(id, request, AppScene::default(), 30));
    let next = open(&mut ui, id, 40);
    shell.trusted_applications_mut().uninstall(id, 3).unwrap();
    ui.sync_applications(&shell);
    assert_eq!(ui.open_task_count(), 0);
    assert_eq!(ui.modal(), None);
    assert!(!ui.complete_application(id, next, AppScene::default(), 50));
}
#[test]
fn bottom_edge_wins_over_keyboard_and_unvalidated_scenes_never_enter_the_cache() {
    let (shell, mut ui, id) = setup();
    ui.activate(Action::ReducedMotion, 0);
    let request = open(&mut ui, id, 10);
    let mut scene = AppScene::default();
    scene.nodes[0] = Some(Node {
        id: 1,
        kind: NodeKind::TextInput,
        x: 24,
        y: 300,
        width: 432,
        height: 60,
        text: Text::EMPTY,
        value: 0,
    });
    assert!(ui.complete_application(id, request, scene, 20));
    ui.activate(Action::FocusApplication(1), 30);
    assert!(ui.keyboard().focused());
    let y = gen_ui::HEIGHT as i32 - 2;
    swipe(&mut ui, &shell, (240, y), (240, y - 150), 100, 100);
    assert_eq!(ui.screen(), Screen::Home);
    assert_eq!(ui.modal(), None);
    assert!(!ui.keyboard().focused());
    let request = open(&mut ui, id, 500);
    scene.nodes[0].as_mut().unwrap().width = 900;
    assert!(!ui.complete_application(id, request, scene, 510));
    ui.open(Modal::Unlock, 600);
    swipe(&mut ui, &shell, (240, y), (240, y - 200), 700, 450);
    assert_eq!(ui.modal(), Some(Modal::Unlock));
    assert!(!ui.navigation_available());
}
#[test]
fn compositor_reuses_the_window_surface_then_clears_its_private_pixels() {
    let (shell, mut ui, id) = setup();
    open(&mut ui, id, 0);
    let mut renderer = gen_ui::gpu_scene::SceneRenderer::default();
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    for now in [0, 80, 160, 260] {
        let mut frame = SceneFrame::new(&mut commands, 1);
        renderer.render(&mut frame, &mut ui, &shell, now, 4);
        let builds = frame
            .commands()
            .unwrap()
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    Command::Begin {
                        target: ImageId::SCENE,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(
            builds,
            usize::from(now == 80),
            "the icon-only entry needs no private build; the first visible surface is built once"
        );
        if now > 0 {
            assert!(
                !frame
                    .commands()
                    .unwrap()
                    .iter()
                    .any(|command| matches!(command, Command::Blur { .. }))
            );
        }
    }
    let mut frame = SceneFrame::new(&mut commands, 1);
    renderer.render(&mut frame, &mut ui, &shell, 400, 4);
    assert!(frame.commands().unwrap().contains(&Command::Begin {
        target: ImageId::SCENE,
        clear: 0
    }));
    assert!(ui.application_visible());
}
#[test]
fn malformed_coordinates_cancel_a_lift_without_suspending_the_foreground() {
    let (shell, mut ui, id) = setup();
    ui.navigate(Screen::Applications, 0);
    open(&mut ui, id, 500);
    render(&mut ui, &shell, 900);
    let y = gen_ui::HEIGHT as i32 - 2;
    ui.pointer(240, y, Phase::Down, &shell, 1000);
    ui.pointer(240, y - 80, Phase::Move, &shell, 1050);
    assert!(ui.application_visible());
    ui.pointer(i32::MIN, i32::MAX, Phase::Move, &shell, 1100);
    render(&mut ui, &shell, 1500);
    assert!(ui.application_visible());
    assert_eq!(ui.modal(), Some(Modal::Application(id)));
}
