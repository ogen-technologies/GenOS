//! The QMP observer receives only visible, clipped public geometry.
#[path = "support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_app_contract::{
    AppId, Text,
    scene::{AppScene, Node, NodeKind, ViewportMetrics, segmented::SceneSet},
};
use gen_ui::{Action, Effect, UiState};

#[test]
fn passive_geometry_does_not_enable_input_and_disappears_on_retirement() {
    let mut shell = gen_shell::Shell::new();
    shell.execute("unlock", 0, &mut String::new()).unwrap();
    let mut ui = Box::new(UiState::new());
    ui.sync_applications(&shell);
    ui.activate(Action::ReducedMotion, 0);
    let Some(Effect::Task(gen_app_contract::tasks::TaskIntent::Open { request, .. })) =
        ui.activate(Action::Launch(AppId::Notes), 0)
    else {
        panic!("native task request")
    };
    let mut scene = AppScene {
        viewport: Some(ViewportMetrics {
            revision: 1,
            ..ViewportMetrics::legacy()
        }),
        ..AppScene::default()
    };
    scene.nodes[0] = Some(Node {
        id: 8003,
        kind: NodeKind::Text,
        x: 20,
        y: 80,
        width: 100,
        height: 40,
        value: 0,
        text: Text::literal("Private fixture text"),
    });
    let set = SceneSet::from_segments(1, [scene]).unwrap();
    assert!(ui.complete_application_set(AppId::Notes, request, set, None, 1));
    let passive = ui.application_node_rect(8003, 1000).unwrap();
    assert_eq!((passive.x, passive.w, passive.h), (20, 100, 40));
    assert!(ui.application_target(8003, 1000).is_none());
    let (geometry, counts) = allocations::measure(|| ui.application_geometry(1000).next());
    assert_eq!(counts, allocations::Counts::default());
    assert_eq!(geometry, Some((8003, NodeKind::Text, passive)));
    ui.revoke_private_content(1100);
    assert!(ui.application_node_rect(8003, 1101).is_none());
    assert!(ui.application_geometry(1101).next().is_none());
}
