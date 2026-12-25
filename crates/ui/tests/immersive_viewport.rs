//! Immersive ABI6 scenes negotiate the same content slot used by draw and hit.
#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;

use gen_app_contract::{
    AppId, Text,
    scene::{
        AppScene, Node, NodeKind, ViewChrome, ViewportMetrics, Visibility, segmented::SceneSet,
    },
    tasks::TaskIntent,
};
use gen_desktop::windows::Mode;
use gen_graphics::{Command, MAX_COMMANDS, SceneFrame};
use gen_shell::Shell;
use gen_ui::{Action, Effect, Renderer, Screen, UiState, ViewportRequest};

fn fixture() -> (Shell, Box<UiState>, u64) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    shell.trusted_applications_mut().admit_studio(0).unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    assert_eq!(ui.window_mode(), Mode::Immersive);
    let Some(Effect::Task(TaskIntent::Open {
        app: AppId::Studio,
        request,
    })) = ui.activate(Action::Launch(AppId::Studio), 0)
    else {
        panic!("admitted Studio task")
    };
    (shell, ui, request)
}
fn bootstrap() -> AppScene {
    let mut s = AppScene {
        title: Text::literal("Studio"),
        ..AppScene::default()
    };
    s.nodes[0] = Some(Node {
        id: 1,
        kind: NodeKind::Label,
        x: 24,
        y: 24,
        width: 200,
        height: 44,
        text: Text::literal("Préparation de la vue…"),
        value: 0,
    });
    s
}
fn responsive(generation: u64, viewport: ViewportMetrics, chrome: ViewChrome) -> SceneSet {
    let mut s = AppScene {
        title: Text::literal("Studio"),
        viewport: Some(viewport),
        chrome,
        ..AppScene::default()
    };
    s.nodes[0] = Some(Node {
        id: 50,
        kind: NodeKind::Canvas,
        x: 0,
        y: 0,
        width: viewport.width,
        height: viewport.height,
        text: Text::EMPTY,
        value: 0,
    });
    s.nodes[1] = Some(Node {
        id: 36,
        kind: NodeKind::Command,
        x: viewport.width - 100,
        y: 20,
        width: 96,
        height: 44,
        text: Text::literal("Contenu"),
        value: 0,
    });
    SceneSet::from_segments(generation, [s]).unwrap()
}
fn admit_bootstrap(ui: &mut UiState, request: u64) -> ViewportRequest {
    assert!(ui.complete_application(AppId::Studio, request, bootstrap(), 1));
    ui.take_viewport_request()
        .expect("bootstrap starts content negotiation")
}

#[test]
fn studio_bootstrap_negotiates_the_actual_immersive_slot_without_a_desktop_window() {
    let (shell, mut ui, request) = fixture();
    assert!(
        ui.take_viewport_request().is_none(),
        "task must respond first"
    );
    let v = admit_bootstrap(&mut ui, request);
    assert_eq!(v.request, request);
    assert_eq!(v.window.app, AppId::Studio);
    assert_eq!(v.window.generation, request);
    assert!(ui.desktop_window(AppId::Studio).is_none());
    let host = gen_ui::layout::application::AppLayout::host_immersive(ViewChrome::default());
    assert_eq!(i32::from(v.viewport.width), host.content.w);
    assert_eq!(i32::from(v.viewport.height), host.content.h);
    let (_, counts) = allocations::measure(|| {
        assert!(ui.retry_viewport_request(v));
        assert_eq!(ui.take_viewport_request(), Some(v));
        assert!(ui.take_viewport_request().is_none());
    });
    assert_eq!(counts, allocations::Counts::default());
    let wrong = ViewportMetrics {
        revision: v.viewport.revision + 1,
        ..v.viewport
    };
    assert!(!ui.complete_application_set(
        AppId::Studio,
        request,
        responsive(1, wrong, ViewChrome::default()),
        None,
        2
    ));
    assert!(ui.complete_application_set(
        AppId::Studio,
        request,
        responsive(2, v.viewport, ViewChrome::default()),
        None,
        3
    ));
    assert!(ui.take_viewport_request().is_none());
    assert_eq!(ui.application_layout().content, host.content);
    let target = ui.application_target(36, 1000).unwrap();
    assert_eq!(target.x, host.content.x + i32::from(v.viewport.width) - 100);
    assert_eq!(target.y, host.content.y + 20);
    assert_eq!(
        gen_ui::layout::hit(&ui, &shell, target.x + 48, target.y + 22),
        Some(Action::AppEvent(
            AppId::Studio,
            gen_app_contract::scene::AppEvent::Activate(36)
        ))
    );
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut memory = vec![0; gen_ui::CACHE_PIXELS];
    let mut commands = vec![Command::EMPTY; MAX_COMMANDS];
    let mut renderer = Renderer::new(&mut memory).unwrap();
    let mut gpu = gen_ui::gpu_scene::SceneRenderer::default();
    let (_, counts) = allocations::measure(|| {
        renderer.render(&mut pixels, &mut ui, &shell, 1000);
        let mut frame = SceneFrame::new(&mut commands, 1000);
        gpu.prepare(&mut frame, &mut ui, &shell, 1000, 4)
            .unwrap()
            .commit(&mut gpu, &mut ui);
    });
    assert_eq!(counts, allocations::Counts::default());
}

#[test]
fn immersive_chrome_change_renegotiates_and_rejects_old_viewport_replies() {
    let (_, mut ui, request) = fixture();
    let first = admit_bootstrap(&mut ui, request);
    assert!(ui.complete_application_set(
        AppId::Studio,
        request,
        responsive(1, first.viewport, ViewChrome::default()),
        None,
        2
    ));
    let chrome = ViewChrome {
        system_header: Visibility::Hidden,
        titlebar: Visibility::Hidden,
        can_go_back: false,
    };
    assert!(ui.complete_application_set(
        AppId::Studio,
        request,
        responsive(2, first.viewport, chrome),
        None,
        3
    ));
    let next = ui.take_viewport_request().unwrap();
    let host = gen_ui::layout::application::AppLayout::host_immersive(chrome);
    assert!(next.viewport.revision > first.viewport.revision);
    assert_eq!(i32::from(next.viewport.height), host.content.h);
    assert!(next.viewport.height > first.viewport.height);
    assert!(!ui.retry_viewport_request(first));
    assert!(!ui.complete_application_set(
        AppId::Studio,
        request,
        responsive(3, first.viewport, chrome),
        None,
        4
    ));
    assert!(ui.complete_application_set(
        AppId::Studio,
        request,
        responsive(4, next.viewport, chrome),
        None,
        5
    ));
    assert_eq!(ui.application_layout().content, host.content);
    assert!(ui.application_layout().titlebar.is_none());
}

#[test]
fn resumed_immersive_task_can_negotiate_before_its_first_drawable_reply_and_lock_retires_it() {
    let (_, mut ui, request) = fixture();
    let first = admit_bootstrap(&mut ui, request);
    assert!(ui.complete_application_set(
        AppId::Studio,
        request,
        responsive(1, first.viewport, ViewChrome::default()),
        None,
        2
    ));
    ui.navigate(Screen::Home, 1000);
    let Some(Effect::Task(TaskIntent::Open {
        request: resumed, ..
    })) = ui.activate(Action::ResumeTask(AppId::Studio), 1100)
    else {
        panic!("resume")
    };
    assert!(resumed > request);
    assert!(!ui.complete_application_set(
        AppId::Studio,
        request,
        responsive(2, first.viewport, ViewChrome::default()),
        None,
        1101
    ));
    assert!(
        ui.take_viewport_request().is_none(),
        "old response cannot admit a new presentation"
    );
    assert!(!ui.complete_application_set(
        AppId::Studio,
        resumed,
        responsive(3, first.viewport, ViewChrome::default()),
        None,
        1102
    ));
    let next = ui
        .take_viewport_request()
        .expect("valid response admits negotiation even before ready");
    assert_eq!(next.request, resumed);
    assert_eq!(next.window.generation, resumed);
    assert!(next.viewport.revision > first.viewport.revision);
    assert!(!ui.retry_viewport_request(first));
    assert!(ui.complete_application_set(
        AppId::Studio,
        resumed,
        responsive(4, next.viewport, ViewChrome::default()),
        None,
        1103
    ));
    ui.revoke_private_content(1200);
    assert!(ui.take_viewport_request().is_none());
    assert!(!ui.retry_viewport_request(next));
    assert!(!ui.complete_application_set(
        AppId::Studio,
        resumed,
        responsive(5, next.viewport, ViewChrome::default()),
        None,
        1201
    ));
}

#[test]
fn immersive_canvas_routes_real_down_move_up_after_a_toolbar_action_and_a_late_publication() {
    use gen_app_contract::scene::{AppEvent, segmented::PointerPhase};
    let (shell, mut ui, request) = fixture();
    let viewport = admit_bootstrap(&mut ui, request).viewport;
    let mut scene = AppScene {
        viewport: Some(viewport),
        ..AppScene::default()
    };
    scene.chrome.can_go_back = true;
    scene.nodes[0] = Some(Node {
        id: 50,
        kind: NodeKind::Canvas,
        x: 12,
        y: 132,
        width: viewport.width - 24,
        height: viewport.height - 212,
        text: Text::EMPTY,
        value: Node::CONTINUOUS_CAPTURE,
    });
    scene.nodes[1] = Some(Node {
        id: 20,
        kind: NodeKind::Command,
        x: 12,
        y: 60,
        width: 80,
        height: 44,
        text: Text::literal("Canevas"),
        value: 0,
    });
    scene.nodes[2] = Some(Node {
        id: 8005,
        kind: NodeKind::Text,
        x: 28,
        y: 148,
        width: 200,
        height: 64,
        text: Text::literal("Texte"),
        value: 2,
    });
    assert!(ui.complete_application_set(
        AppId::Studio,
        request,
        SceneSet::from_segments(7, [scene]).unwrap(),
        None,
        2
    ));
    let r = ui.application_target(20, 1000).unwrap();
    let (tx, ty) = (r.x + r.w / 2, r.y + r.h / 2);
    ui.pointer(tx, ty, gen_ui::Phase::Down, &shell, 1000);
    assert_eq!(
        ui.pointer(tx, ty, gen_ui::Phase::Up, &shell, 1020),
        Some(Effect::AppEvent(AppId::Studio, AppEvent::Activate(20)))
    );
    let r = ui.application_node_rect(8005, 1100).unwrap();
    let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
    assert_eq!(x, 128);
    assert_eq!(y, ui.application_layout().content.y + 180);
    assert!(
        ui.pointer(x, y, gen_ui::Phase::Down, &shell, 1100)
            .is_none()
    );
    let Some((AppId::Studio, AppEvent::Pointer(down))) = ui.take_application_event() else {
        panic!("immersive Down must reach the raw Canvas stream")
    };
    assert_eq!(down.node, 50);
    assert_eq!(down.phase, PointerPhase::Down);
    assert_eq!((down.x, down.y), (128, 180));
    assert!(ui.complete_application_set(
        AppId::Studio,
        request,
        SceneSet::from_segments(8, [scene]).unwrap(),
        None,
        1101
    ));
    let (_, counts) = allocations::measure(|| {
        assert!(
            ui.pointer(x + 18, y + 12, gen_ui::Phase::Move, &shell, 1102)
                .is_none()
        );
        let Some((AppId::Studio, AppEvent::Pointer(sample))) = ui.take_application_event() else {
            panic!("Move must follow Down")
        };
        assert_eq!(
            (sample.x, sample.y, sample.phase),
            (146, 192, PointerPhase::Move)
        );
        assert_eq!(sample.scene_generation, down.scene_generation);
        assert!(
            ui.pointer(x + 36, y + 24, gen_ui::Phase::Up, &shell, 1103)
                .is_none()
        );
        let Some((AppId::Studio, AppEvent::Pointer(sample))) = ui.take_application_event() else {
            panic!("Up must terminate the same stream")
        };
        assert_eq!(
            (sample.x, sample.y, sample.phase),
            (164, 204, PointerPhase::Up)
        );
        assert_eq!(sample.scene_generation, down.scene_generation);
    });
    assert_eq!(counts, allocations::Counts::default());
}
