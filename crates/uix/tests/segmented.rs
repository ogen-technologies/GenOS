use gen_app_contract::{
    AppError,
    scene::{AppScene, SCENE_BYTES, ViewportMetrics},
};
use gen_uix::{Bounds, TextStyle};
fn viewport() -> ViewportMetrics {
    ViewportMetrics {
        revision: 7,
        ..ViewportMetrics::legacy()
    }
}
#[test]
fn one_replayed_composition_yields_four_disjoint_bounded_windows() {
    for segment in 0..4 {
        let mut scene = AppScene::default();
        let mut view = gen_uix::segmented::view(&mut scene, "Studio", viewport(), segment).unwrap();
        for index in 0..128 {
            view.text(
                Bounds::new(index % 8 * 50, index / 8 * 30, 48, 24),
                "Nœud",
                TextStyle::Body,
            );
        }
        assert_eq!(view.node_count(), 128);
        view.finish().unwrap();
        assert_eq!(scene.nodes[0].unwrap().id, 1000 + u16::from(segment) * 32);
        assert_eq!(scene.nodes[31].unwrap().id, 1031 + u16::from(segment) * 32);
        let mut wire = [0; SCENE_BYTES];
        let n = scene.encode(&mut wire).unwrap();
        assert!(n <= SCENE_BYTES);
        assert_eq!(AppScene::decode(&wire[..n]), Ok(scene));
    }
}
#[test]
fn a_129th_node_is_refused_in_every_window_and_legacy_32_stays_strict() {
    for segment in 0..4 {
        let mut scene = AppScene::default();
        let mut view = gen_uix::segmented::view(&mut scene, "Studio", viewport(), segment).unwrap();
        for _ in 0..129 {
            view.text(Bounds::new(0, 0, 20, 20), "Nœud", TextStyle::Body);
        }
        assert_eq!(view.finish(), Err(AppError::Capacity));
        assert!(scene.nodes.iter().all(Option::is_none));
    }
    let mut scene = AppScene::default();
    let mut view = gen_uix::View::responsive(&mut scene, "Legacy", viewport());
    for _ in 0..33 {
        view.text(Bounds::new(0, 0, 20, 20), "Nœud", TextStyle::Body);
    }
    assert_eq!(view.finish(), Err(AppError::Capacity));
}
#[test]
fn rectangular_command_is_abi6_and_never_weakens_legacy_circle_validation() {
    let mut scene = AppScene::default();
    let mut view = gen_uix::View::responsive(&mut scene, "Commands", viewport());
    view.button(1, Bounds::new(24, 24, 200, 48), "Enregistrer");
    view.finish().unwrap();
    assert_eq!(
        scene.nodes[0].unwrap().kind,
        gen_app_contract::scene::NodeKind::Command
    );
    let mut bytes = [0; SCENE_BYTES];
    let n = scene.encode(&mut bytes).unwrap();
    assert_eq!(bytes[4], 8);
    assert_eq!(AppScene::decode(&bytes[..n]), Ok(scene));
    bytes[4] = 7;
    assert!(AppScene::decode(&bytes[..n]).is_err());
    let mut invalid = scene;
    invalid.nodes[0].as_mut().unwrap().kind = gen_app_contract::scene::NodeKind::Button;
    assert_eq!(invalid.validate(), Err(AppError::Invalid));
}
#[test]
fn continuous_capture_is_a_canvas_only_abi6_opt_in_without_masking_vector_asset_bits() {
    use gen_app_contract::scene::{Node, NodeKind};
    let mut scene = AppScene::default();
    let mut view = gen_uix::View::responsive(&mut scene, "Canvas", viewport());
    view.canvas_continuous(
        50,
        gen_uix::Bounds::new(0, 0, 100, 100),
        gen_uix::Surface::Glass,
    );
    view.finish().unwrap();
    let node = scene.nodes[0].unwrap();
    assert_eq!(node.kind, NodeKind::Canvas);
    assert!(node.continuous_capture());
    assert_eq!(node.style_value(), gen_uix::Surface::Glass as u16);
    let mut wire = [0; 4096];
    let n = scene.encode(&mut wire).unwrap();
    assert_eq!(wire[4], 8);
    assert!(
        AppScene::decode(&wire[..n]).unwrap().nodes[0]
            .unwrap()
            .continuous_capture()
    );
    let vector = Node {
        kind: NodeKind::Vector,
        value: Node::CONTINUOUS_CAPTURE,
        ..node
    };
    assert_eq!(vector.style_value(), 4);
    assert!(!vector.continuous_capture());
}
