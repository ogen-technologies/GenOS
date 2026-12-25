#[path = "../../ui/tests/support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_app_contract::{
    Text,
    scene::{AppEvent, AppScene, NodeKind, ViewportMetrics},
};
use gen_project_runtime::{Cancellation, Effect, Failure, Host, Session, Ticket};
use gen_studio::*;
struct Offline;
impl Host for Offline {
    fn submit(&mut self, _: Ticket, _: Effect) -> core::result::Result<(), Failure> {
        Err(Failure::Denied)
    }
    fn cancel(&mut self, _: Ticket) -> Cancellation {
        Cancellation::Cancelled
    }
}
fn metrics() -> ViewportMetrics {
    ViewportMetrics {
        width: 320,
        height: 640,
        revision: 1,
        ..ViewportMetrics::legacy()
    }
}
fn project() -> Project {
    let mut p = Project::new([4; 32], "org.test.projection", "Projection").unwrap();
    p.nodes[0].component = Component::Container(Layout::Canvas);
    p
}
fn node(
    p: &mut Project,
    component: Component,
    properties: Vec<(Property, Binding)>,
    w: u16,
    h: u16,
) -> Id {
    let id = p.next_id().unwrap();
    p.serial = id.0;
    p.nodes.push(Node {
        id,
        parent: Some(Id(2)),
        component,
        placement: Placement::Absolute {
            x: 0,
            y: 0,
            width: w,
            height: h,
            layer: 0,
        },
        label: Text::literal("Données"),
        properties,
        action: None,
    });
    id
}
fn session(p: Project) -> Session {
    Session::new(Program::compile(p).unwrap(), 7, 11, false).unwrap()
}
fn all(s: &Session) -> Vec<gen_app_contract::scene::Node> {
    let mut nodes = Vec::new();
    for segment in 0..s.projection_segments().unwrap() {
        let mut scene = AppScene::default();
        s.compose_segment(&mut scene, metrics(), segment).unwrap();
        nodes.extend(scene.nodes.into_iter().flatten());
    }
    nodes
}
#[test]
fn retained_segments_copy_without_allocating_or_evaluating_private_bindings() {
    let mut p = project();
    for _ in 0..65 {
        node(
            &mut p,
            Component::Text,
            vec![(
                Property::Content,
                Binding::Constant(Value::Text("Privé".into())),
            )],
            100,
            44,
        );
    }
    let mut s = session(p);
    s.prepare_projection(metrics()).unwrap();
    assert_eq!(s.projection_segments().unwrap(), 3);
    let mut scene = AppScene::default();
    assert_eq!(s.compose_scene(&mut scene, metrics()), Err(Error::Capacity));
    assert_eq!(scene.nodes.iter().flatten().count(), 0);
    let (_, counts) = allocations::measure(|| {
        for segment in 0..3 {
            s.compose_segment(&mut scene, metrics(), segment).unwrap();
        }
    });
    assert_eq!(counts, allocations::Counts::default());
    assert_eq!(all(&s).len(), 65);
    s.revoke(&mut Offline);
    assert_eq!(
        s.compose_segment(&mut scene, metrics(), 0),
        Err(Error::Denied)
    );
    assert!(scene.nodes.iter().all(Option::is_none));
}
#[test]
fn list_and_table_expose_actual_values_and_bounded_row_and_column_pagination() {
    let mut p = project();
    node(
        &mut p,
        Component::List,
        vec![(
            Property::Value,
            Binding::Constant(Value::Array(
                (0..20).map(|n| Value::Text(format!("Ligne {n}"))).collect(),
            )),
        )],
        320,
        480,
    );
    let mut s = session(p);
    s.prepare_projection(metrics()).unwrap();
    let first = all(&s);
    assert!(first.iter().any(|n| n.text.as_str() == "Ligne 0"));
    assert!(!first.iter().any(|n| n.text.as_str() == "Ligne 8"));
    let next = first
        .iter()
        .find(|n| n.text.as_str() == "Suivants")
        .unwrap()
        .id;
    s.on_event(AppEvent::Activate(next), 0, &mut Offline)
        .unwrap();
    assert_eq!(s.projection_segments(), Err(Error::Stale));
    s.prepare_projection(metrics()).unwrap();
    assert!(all(&s).iter().any(|n| n.text.as_str() == "Ligne 8"));
    let mut p = project();
    node(
        &mut p,
        Component::Table,
        vec![(
            Property::Value,
            Binding::Constant(Value::Array(vec![Value::Array(
                (0..7).map(Value::Integer).collect(),
            )])),
        )],
        320,
        480,
    );
    let mut s = session(p);
    s.prepare_projection(metrics()).unwrap();
    let first = all(&s);
    assert!(first.iter().any(|n| n.text.as_str() == "0"));
    assert!(!first.iter().any(|n| n.text.as_str() == "6"));
    let next = first
        .iter()
        .find(|n| n.text.as_str() == "Colonnes après")
        .unwrap()
        .id;
    s.on_event(AppEvent::Activate(next), 0, &mut Offline)
        .unwrap();
    s.prepare_projection(metrics()).unwrap();
    assert!(all(&s).iter().any(|n| n.text.as_str() == "6"));
}
#[test]
fn chart_uses_numeric_bars_and_toggle_slider_change_only_typed_bound_memory() {
    let mut p = project();
    node(
        &mut p,
        Component::Chart,
        vec![(
            Property::Value,
            Binding::Constant(Value::Array([0, 25, 50, 100].map(Value::Integer).into())),
        )],
        320,
        480,
    );
    let mut s = session(p);
    s.prepare_projection(metrics()).unwrap();
    let values: Vec<_> = all(&s)
        .into_iter()
        .filter(|n| n.kind == NodeKind::Progress)
        .map(|n| n.value)
        .collect();
    assert_eq!(values, vec![0, 250, 500, 1000]);
    let mut p = project();
    p.serial = 5;
    for (id, kind, initial) in [
        (Id(4), ValueType::Boolean, Value::Boolean(false)),
        (Id(5), ValueType::Integer, Value::Integer(10)),
    ] {
        p.memories.push(Memory {
            id,
            provider: Id(3),
            name: Text::literal("Valeur"),
            kind,
            initial,
            persistent: false,
        });
    }
    node(
        &mut p,
        Component::Toggle,
        vec![(
            Property::Value,
            Binding::Source {
                memory: Id(4),
                path: vec![],
            },
        )],
        320,
        44,
    );
    node(
        &mut p,
        Component::Slider,
        vec![(
            Property::Value,
            Binding::Source {
                memory: Id(5),
                path: vec![],
            },
        )],
        320,
        44,
    );
    let mut s = session(p);
    s.prepare_projection(metrics()).unwrap();
    s.on_event(AppEvent::Activate(2), 1, &mut Offline).unwrap();
    assert_eq!(s.value(Id(4)).unwrap().value, Value::Boolean(true));
    s.on_event(
        AppEvent::TextChanged(3, Text::literal("100")),
        2,
        &mut Offline,
    )
    .unwrap();
    assert_eq!(s.value(Id(5)).unwrap().value, Value::Integer(100));
    assert_eq!(
        s.on_event(
            AppEvent::TextChanged(3, Text::literal("101")),
            3,
            &mut Offline
        ),
        Err(Error::Invalid)
    );
    s.prepare_projection(metrics()).unwrap();
    assert!(
        all(&s)
            .iter()
            .any(|n| n.kind == NodeKind::Progress && n.value == 1000)
    );
}
#[test]
fn image_requires_a_signed_vector_reference_and_capacity_never_truncates() {
    let mut p = project();
    node(
        &mut p,
        Component::Image,
        vec![(Property::Content, Binding::Constant(Value::Integer(1)))],
        128,
        96,
    );
    let mut s = session(p);
    s.prepare_projection(metrics()).unwrap();
    assert!(
        all(&s)
            .iter()
            .any(|n| n.kind == NodeKind::Vector && n.value == 1)
    );
    let mut p = project();
    node(
        &mut p,
        Component::Image,
        vec![(
            Property::Content,
            Binding::Constant(Value::Text("untrusted path".into())),
        )],
        128,
        96,
    );
    assert_eq!(
        session(p).prepare_projection(metrics()),
        Err(Error::Unsupported)
    );
    let mut p = project();
    for _ in 0..129 {
        node(&mut p, Component::Text, vec![], 100, 44);
    }
    let mut s = session(p);
    assert_eq!(s.prepare_projection(metrics()), Err(Error::Capacity));
    assert_eq!(s.projection_segments(), Err(Error::Stale));
}
#[test]
fn hidden_or_disabled_ancestors_cover_children_and_stale_unknown_actions_are_nonfatal() {
    for property in [Property::Visible, Property::Enabled] {
        let mut p = project();
        p.serial = 5;
        p.memories.push(Memory {
            id: Id(4),
            provider: Id(3),
            name: Text::literal("Compteur"),
            kind: ValueType::Boolean,
            initial: Value::Boolean(false),
            persistent: false,
        });
        p.controllers.push(Controller {
            id: Id(5),
            provider: Id(3),
            name: Text::literal("Activer"),
            steps: vec![Step::Set {
                memory: Id(4),
                value: Binding::Constant(Value::Boolean(true)),
            }],
        });
        p.nodes[0]
            .properties
            .push((property, Binding::Constant(Value::Boolean(false))));
        node(
            &mut p,
            Component::Button,
            vec![(
                Property::Content,
                Binding::Constant(Value::Text("Privé".into())),
            )],
            320,
            44,
        );
        p.nodes[1].action = Some(Id(5));
        let mut s = session(p);
        s.prepare_projection(metrics()).unwrap();
        let nodes = all(&s);
        if property == Property::Visible {
            assert!(nodes.is_empty());
        } else {
            assert_eq!(nodes.len(), 1);
            assert_eq!(nodes[0].kind, NodeKind::Text);
        }
        for id in [0, 2, 65535] {
            s.on_event(AppEvent::Activate(id), 0, &mut Offline).unwrap();
        }
        s.on_event(
            AppEvent::TextChanged(60000, Text::literal("forgé")),
            0,
            &mut Offline,
        )
        .unwrap();
        assert_eq!(s.value(Id(4)).unwrap().value, Value::Boolean(false));
    }
}
fn column(rows: usize) -> Project {
    let mut p = Project::new([12; 32], "org.test.column", "Liste native").unwrap();
    for index in 0..rows {
        let id = p.next_id().unwrap();
        p.serial = id.0;
        p.nodes.push(Node {
            id,
            parent: Some(Id(2)),
            placement: Placement::Flow {
                weight: 0,
                minimum: [44, 48],
            },
            component: Component::Button,
            label: Text::new(&format!("Action {index}")).unwrap(),
            properties: vec![],
            action: None,
        });
    }
    p
}
#[test]
fn intrinsic_rows_scroll_to_the_end_without_hidden_controls_or_allocating_on_resize() {
    let mut s = session(column(20));
    s.prepare_projection(metrics()).unwrap();
    let mut scene = AppScene::default();
    s.compose_segment(&mut scene, metrics(), 0).unwrap();
    assert_eq!(scene.scroll.unwrap().content_height, 1220);
    assert!(
        scene
            .nodes
            .iter()
            .flatten()
            .any(|n| n.text.as_str() == "Action 0")
    );
    assert!(
        !scene
            .nodes
            .iter()
            .flatten()
            .any(|n| n.text.as_str() == "Action 19")
    );
    let (_, counts) = allocations::measure(|| {
        for offset in [60, 180, 300, 580] {
            s.on_event(AppEvent::ScrollWindow(offset), offset as u64, &mut Offline)
                .unwrap();
            s.prepare_projection(metrics()).unwrap();
            s.compose_segment(&mut scene, metrics(), 0).unwrap();
        }
    });
    assert_eq!(counts, allocations::Counts::default());
    assert_eq!(scene.scroll.unwrap().offset, 580);
    assert!(
        scene
            .nodes
            .iter()
            .flatten()
            .any(|n| n.text.as_str() == "Action 19")
    );
    let (_, counts) = allocations::measure(|| {
        for revision in 2..10 {
            let viewport = ViewportMetrics {
                width: 320 + revision as u16 * 4,
                height: 640,
                revision,
                ..metrics()
            };
            s.prepare_projection(viewport).unwrap();
            s.compose_segment(&mut scene, viewport, 0).unwrap();
        }
    });
    assert_eq!(counts, allocations::Counts::default());
}
#[test]
fn plan_reuses_validated_owner_storage_and_keeps_intrinsic_growing_and_clipping_rules() {
    use gen_project_runtime::layout::Plan;
    let mut p = column(2);
    p.nodes[2].placement = Placement::Flow {
        weight: 1,
        minimum: [44, 48],
    };
    let workspace = Workspace::new(p).unwrap();
    let mut plan = Plan::prepare(workspace.project(), Id(1), 320, 320).unwrap();
    assert_eq!(plan.nodes()[1].bounds.height, 48);
    assert_eq!(plan.nodes()[2].bounds.height, 228);
    let (_, counts) = allocations::measure(|| {
        for width in 320..400 {
            plan.reconfigure(&workspace, Id(1), width, 320).unwrap();
        }
    });
    assert_eq!(counts, allocations::Counts::default());
    let workspace = Workspace::new(column(2)).unwrap();
    let clipped = Plan::prepare(workspace.project(), Id(1), 320, 100).unwrap();
    assert_eq!(clipped.nodes()[2].bounds.height, 8);
    let scrolled = Plan::prepare_scroll(workspace.project(), Id(1), 320, 100).unwrap();
    assert_eq!(scrolled.content_height(), 140);
    assert_eq!(scrolled.nodes()[2].bounds.height, 48);
}
#[test]
fn formula_text_array_and_ancestor_visibility_reflow_are_borrowed_without_allocations() {
    let mut p = project();
    p.serial = 5;
    p.memories.push(Memory {
        id: Id(4),
        provider: Id(3),
        name: Text::literal("Titre"),
        kind: ValueType::Text,
        initial: Value::Text("visible".into()),
        persistent: false,
    });
    p.memories.push(Memory {
        id: Id(5),
        provider: Id(3),
        name: Text::literal("Lignes"),
        kind: ValueType::Array,
        initial: Value::Array(
            (0..16)
                .map(|index| Value::Text(format!("Valeur {index}")))
                .collect(),
        ),
        persistent: false,
    });
    p.nodes[0].properties.push((
        Property::Visible,
        Binding::Formula("$4 == \"visible\"".into()),
    ));
    node(
        &mut p,
        Component::List,
        vec![(Property::Value, Binding::Formula("$5".into()))],
        320,
        480,
    );
    let mut s = session(p);
    s.prepare_projection(metrics()).unwrap();
    let mut scene = AppScene::default();
    let (_, counts) = allocations::measure(|| {
        for revision in 2..8 {
            let viewport = ViewportMetrics {
                width: 320 + revision as u16 * 4,
                revision,
                ..metrics()
            };
            s.prepare_projection(viewport).unwrap();
            s.compose_segment(&mut scene, viewport, 0).unwrap();
        }
    });
    assert_eq!(counts, allocations::Counts::default());
    assert!(
        scene
            .nodes
            .iter()
            .flatten()
            .any(|node| node.text.as_str() == "Valeur 0")
    );
}
