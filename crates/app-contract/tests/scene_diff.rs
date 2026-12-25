use gen_app_contract::{
    Text,
    scene::{AppScene, Node, NodeKind, SceneDiff, style},
};
#[test]
fn content_mask_keeps_order_identity_and_geometry_conservative() {
    let mut original = AppScene::default();
    for i in 0..32 {
        original.nodes[i] = Some(Node {
            id: i as u16 + 1,
            kind: NodeKind::Text,
            x: 0,
            y: i as u16 * 20,
            width: 100,
            height: 20,
            text: Text::literal("Initial"),
            value: 2,
        });
    }
    original.validate().unwrap();
    assert_eq!(original.difference(&original), SceneDiff::Identical);
    let mut changed = original;
    changed.nodes[31].as_mut().unwrap().text = Text::literal("Autre texte");
    assert_eq!(
        changed.difference(&original),
        SceneDiff::Content { nodes: 1 << 31 }
    );
    changed.nodes[2].as_mut().unwrap().value = 1;
    assert_eq!(
        changed.difference(&original),
        SceneDiff::Content {
            nodes: (1 << 31) | 4
        }
    );
    for change in 0..7 {
        let mut s = original;
        match change {
            0 => s.nodes.swap(0, 1),
            1 => s.nodes[0].as_mut().unwrap().x += 1,
            2 => s.nodes[0].as_mut().unwrap().value |= style::BOTTOM,
            3 => s.nodes[0].as_mut().unwrap().id = 99,
            4 => s.nodes[31] = None,
            5 => s.title = Text::literal("New title"),
            _ => s.chrome.titlebar = gen_app_contract::scene::Visibility::Hidden,
        }
        assert_eq!(s.difference(&original), SceneDiff::Structure, "{change}");
    }
}
