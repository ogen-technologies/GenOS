//! Live source replies cannot steal a stable command press or newer typing.
#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_app_contract::{
    AppId, Text,
    scene::{AppEvent, AppScene, Node, NodeKind, ViewportMetrics, segmented::SceneSet},
    tasks::TaskIntent,
};
use gen_desktop::windows::Mode;
use gen_shell::Shell;
use gen_ui::{Action, Effect, Phase, UiState};

fn scene(generation: u64, viewport: ViewportMetrics, text: &str, structure: bool) -> SceneSet {
    let mut s = AppScene {
        viewport: Some(viewport),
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
        value: Node::CONTINUOUS_CAPTURE,
    });
    s.nodes[1] = Some(Node {
        id: 36,
        kind: NodeKind::Command,
        x: viewport.width - 110,
        y: 20,
        width: 100,
        height: 44,
        text: Text::literal("Contenu"),
        value: 0,
    });
    s.nodes[2] = Some(Node {
        id: 701,
        kind: NodeKind::TextInput,
        x: viewport.width - 210,
        y: 80,
        width: 200,
        height: 44,
        text: Text::new(text).unwrap(),
        value: 0,
    });
    s.nodes[3] = Some(Node {
        id: 34,
        kind: NodeKind::Command,
        x: viewport.width - 210,
        y: 140,
        width: 200,
        height: 44,
        text: Text::literal("Appliquer"),
        value: 0,
    });
    if structure {
        s.nodes[4] = Some(Node {
            id: 8005,
            kind: NodeKind::Text,
            x: 12,
            y: 20,
            width: 44,
            height: 30,
            text: Text::literal("Texte"),
            value: 2,
        });
    }
    SceneSet::from_segments(generation, [s]).unwrap()
}
fn fixture() -> (Shell, Box<UiState>, u64, ViewportMetrics) {
    let mut shell = Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.set_window_mode(Mode::Windowed, 0);
    ui.activate(Action::ReducedMotion, 0);
    let Some(Effect::Task(TaskIntent::Open { request, .. })) =
        ui.activate(Action::Launch(AppId::Notes), 0)
    else {
        panic!("launch")
    };
    assert!(ui.complete_application(AppId::Notes, request, AppScene::default(), 1));
    let viewport = ui.take_viewport_request().unwrap().viewport;
    assert!(ui.complete_application_set(
        AppId::Notes,
        request,
        scene(1, viewport, "Texte", false),
        None,
        2
    ));
    (shell, ui, request, viewport)
}
fn click(ui: &mut UiState, shell: &Shell, node: u16, now: u64) -> Option<Effect> {
    let r = ui.application_target(node, now).expect("visible target");
    assert!(
        ui.pointer(r.x + r.w / 2, r.y + r.h / 2, Phase::Down, shell, now)
            .is_none()
    );
    ui.pointer(r.x + r.w / 2, r.y + r.h / 2, Phase::Up, shell, now + 20)
}
#[test]
fn command_at_the_right_of_the_window_survives_an_unrelated_structural_reply_during_press() {
    let (shell, mut ui, request, viewport) = fixture();
    assert_eq!(
        click(&mut ui, &shell, 36, 1000),
        Some(Effect::AppEvent(AppId::Notes, AppEvent::Activate(36)))
    );
    let r = ui.application_target(36, 1100).unwrap();
    let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
    assert!(ui.pointer(x, y, Phase::Down, &shell, 1100).is_none());
    assert!(ui.complete_application_set(
        AppId::Notes,
        request,
        scene(2, viewport, "Texte", true),
        None,
        1101
    ));
    let (effect, counts) = allocations::measure(|| ui.pointer(x, y, Phase::Up, &shell, 1120));
    assert_eq!(counts, allocations::Counts::default());
    assert_eq!(
        effect,
        Some(Effect::AppEvent(AppId::Notes, AppEvent::Activate(36)))
    );
}
#[test]
fn replacing_or_moving_a_pressed_command_still_cancels_activation() {
    let (shell, mut ui, request, viewport) = fixture();
    for (index, moved) in [false, true].into_iter().enumerate() {
        assert!(ui.complete_application_set(
            AppId::Notes,
            request,
            scene(10 + index as u64 * 2, viewport, "Texte", false),
            None,
            1000 + index as u64 * 100
        ));
        let now = 1010 + index as u64 * 100;
        let r = ui.application_target(36, now).unwrap();
        let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
        assert!(ui.pointer(x, y, Phase::Down, &shell, now).is_none());
        let base = scene(11 + index as u64 * 2, viewport, "Texte", true);
        let mut changed = *base.first();
        let button = changed.nodes[1].as_mut().unwrap();
        if moved {
            button.x -= 12;
        } else {
            button.text = Text::literal("Supprimer");
        }
        assert!(ui.complete_application_set(
            AppId::Notes,
            request,
            SceneSet::from_segments(11 + index as u64 * 2, [changed]).unwrap(),
            None,
            now + 1
        ));
        assert!(ui.pointer(x, y, Phase::Up, &shell, now + 20).is_none());
    }
}

#[test]
fn bootstrap_pixels_are_retired_when_responsive_content_reuses_its_generation() {
    let (shell, mut ui, request, mut viewport) = fixture();
    let maximize = ui.desktop_window_controls(ui.desktop_window(AppId::Notes).unwrap())[1];
    let (x, y) = (maximize.x + maximize.w / 2, maximize.y + maximize.h / 2);
    ui.pointer(x, y, Phase::Down, &shell, 900);
    ui.pointer(x, y, Phase::Up, &shell, 920);
    if let Some(latest) = ui.take_viewport_request() {
        viewport = latest.viewport;
    }
    let mut bootstrap = AppScene::default();
    bootstrap.nodes[0] = Some(Node {
        id: 1,
        kind: NodeKind::Label,
        x: 24,
        y: 24,
        width: 432,
        height: 56,
        text: Text::literal("Préparation de la vue…"),
        value: 0,
    });
    assert!(ui.complete_application_set(
        AppId::Notes,
        request,
        SceneSet::from_segments(1, [bootstrap]).unwrap(),
        None,
        1000
    ));
    let mut pixels = vec![0; gen_ui::PIXELS];
    let mut memory = vec![0; gen_ui::CACHE_PIXELS];
    let mut renderer = gen_ui::Renderer::new(&mut memory).unwrap();
    renderer.render(&mut pixels, &mut ui, &shell, 1000);
    let old = pixels.clone();
    let body = scene(1, viewport, "Texte", true);
    let mut responsive = *body.first();
    responsive.chrome.can_go_back = true;
    assert!(ui.complete_application_set(
        AppId::Notes,
        request,
        SceneSet::from_segments(1, [responsive]).unwrap(),
        None,
        1010
    ));
    let (_, counts) = allocations::measure(|| renderer.render(&mut pixels, &mut ui, &shell, 1010));
    assert_eq!(counts, allocations::Counts::default());
    assert_ne!(pixels, old);
    let retained = pixels.clone();
    ui.invalidate();
    renderer.render(&mut pixels, &mut ui, &shell, 1010);
    assert_eq!(
        pixels, retained,
        "retained/region output equals a complete source reconstruction"
    );
    assert!(
        ui.application_node_rect(1, 1010).is_none(),
        "bootstrap is absent from the active source"
    );
    let exact = ui.take_viewport_request().unwrap();
    let body = scene(2, exact.viewport, "Texte", true);
    let mut responsive = *body.first();
    responsive.chrome.can_go_back = true;
    assert!(ui.complete_application_set(
        AppId::Notes,
        request,
        SceneSet::from_segments(2, [responsive]).unwrap(),
        None,
        1020
    ));
    renderer.render(&mut pixels, &mut ui, &shell, 1020);
    let retained = pixels.clone();
    ui.invalidate();
    renderer.render(&mut pixels, &mut ui, &shell, 1020);
    assert_eq!(
        pixels, retained,
        "letterbox and new back-row origins are retired with the old mapper"
    );
}
#[test]
fn rapid_typing_keeps_the_latest_draft_across_fifo_scene_echoes_and_enter() {
    let (shell, mut ui, request, viewport) = fixture();
    assert!(click(&mut ui, &shell, 701, 1000).is_none());
    let mut last = None;
    for (i, c) in " Native".chars().enumerate() {
        let effect = ui.key(gen_hal::KeyCode::Character(c), 1100 + i as u64);
        let Some(Effect::AppEvent(_, AppEvent::TextChanged(701, text))) = effect else {
            panic!("typed key reaches app")
        };
        last = Some(text);
        if i == 4 {
            assert!(ui.complete_application_set(
                AppId::Notes,
                request,
                scene(2, viewport, "Texte Nati", false),
                None,
                1104
            ));
        }
    }
    assert_eq!(last.unwrap().as_str(), "Texte Native");
    assert_eq!(ui.application_input_value(701), Some("Texte Native"));
    assert!(ui.complete_application_set(
        AppId::Notes,
        request,
        scene(3, viewport, "Texte Nati", false),
        None,
        1199
    ));
    assert!(ui.key(gen_hal::KeyCode::Enter, 1200).is_none());
    assert_eq!(
        ui.application_input_value(701),
        Some("Texte Native"),
        "Enter cannot discard keys awaiting the source reply"
    );
    assert!(ui.complete_application_set(
        AppId::Notes,
        request,
        scene(4, viewport, "Texte Native", false),
        None,
        1201
    ));
    assert_eq!(ui.application_input_value(701), Some("Texte Native"));
}
