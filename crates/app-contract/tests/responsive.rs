use gen_app_contract::{Text, scene::*};

fn viewport() -> ViewportMetrics {
    ViewportMetrics {
        width: 1280,
        height: 744,
        revision: 17,
        ..ViewportMetrics::legacy()
    }
}
#[test]
fn viewport_seven_roundtrip_is_bounded_and_does_not_reinterpret_legacy_coordinates() {
    let mut scene = AppScene {
        viewport: Some(viewport()),
        title: Text::literal("Responsive"),
        ..AppScene::default()
    };
    scene.nodes[0] = Some(Node {
        id: 1,
        kind: NodeKind::Label,
        x: 900,
        y: 600,
        width: 320,
        height: 80,
        text: Text::literal("Desktop"),
        value: 0,
    });
    let mut bytes = [0; SCENE_BYTES];
    let n = scene.encode(&mut bytes).unwrap();
    assert_eq!(bytes[4], 7);
    assert_eq!(AppScene::decode(&bytes[..n]), Ok(scene));
    scene.viewport = None;
    assert!(scene.validate().is_err());
    scene.nodes.fill(None);
    let n = scene.encode(&mut bytes).unwrap();
    assert_eq!(bytes[4], 1);
    assert_eq!(AppScene::decode(&bytes[..n]).unwrap().viewport, None);
    assert!(core::mem::size_of::<AppScene>() <= 4096);
}
#[test]
fn viewport_event_and_revision_use_the_existing_small_wire_budget() {
    let event = AppEvent::ViewportChanged(viewport());
    let mut bytes = [0; EVENT_BYTES];
    let n = event.encode(&mut bytes).unwrap();
    assert_eq!(n, 21);
    assert_eq!(AppEvent::decode(&bytes[..n]), Ok(event));
    for v in [
        ViewportMetrics {
            revision: 0,
            ..viewport()
        },
        ViewportMetrics {
            width: 1601,
            ..viewport()
        },
        ViewportMetrics {
            text_scale_milli: 0,
            ..viewport()
        },
        ViewportMetrics {
            insets: Insets {
                left: 1280,
                ..Insets::default()
            },
            ..viewport()
        },
    ] {
        assert!(v.validate().is_err());
    }
    let scene = AppScene {
        viewport: Some(viewport()),
        ..AppScene::default()
    };
    let changed = AppScene {
        viewport: Some(ViewportMetrics {
            revision: 18,
            ..viewport()
        }),
        ..scene
    };
    assert_eq!(changed.difference(&scene), SceneDiff::Structure);
}

#[test]
fn virtualized_base_preserves_partial_rows_without_unbounded_node_coordinates() {
    let mut scene = AppScene {
        viewport: Some(ViewportMetrics {
            width: 480,
            height: 200,
            ..viewport()
        }),
        scroll: Some(ScrollWindow {
            window_start: 44,
            offset: 60,
            content_height: 1000,
        }),
        ..AppScene::default()
    };
    scene.nodes[0] = Some(Node {
        id: 1,
        kind: NodeKind::Label,
        x: 0,
        y: 0,
        width: 400,
        height: 44,
        text: Text::literal("Partially visible"),
        value: 0,
    });
    scene.nodes[1] = Some(Node {
        id: 2,
        kind: NodeKind::Label,
        x: 0,
        y: 220,
        width: 400,
        height: 44,
        text: Text::literal("Overscan"),
        value: 0,
    });
    let mut bytes = [0; SCENE_BYTES];
    let n = scene.encode(&mut bytes).unwrap();
    assert_eq!(AppScene::decode(&bytes[..n]), Ok(scene));
    scene.scroll.as_mut().unwrap().window_start = 61;
    assert!(scene.validate().is_err());
    scene.scroll = Some(ScrollWindow {
        window_start: 900,
        offset: 900,
        content_height: 1000,
    });
    assert!(scene.validate().is_err());
    scene.scroll = Some(ScrollWindow {
        window_start: 44,
        offset: 60,
        content_height: 270,
    });
    assert!(scene.validate().is_err());
    let event = AppEvent::ScrollWindow(60);
    let mut bytes = [0; EVENT_BYTES];
    let n = event.encode(&mut bytes).unwrap();
    assert_eq!(n, 5);
    assert_eq!(AppEvent::decode(&bytes[..n]), Ok(event));
}
