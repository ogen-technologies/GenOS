#[path = "../../ui/tests/support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_app_contract::{
    Resource, Text,
    scene::{AppEvent, AppScene, ViewportMetrics},
};
use gen_studio::*;
use gen_studio_app::{
    data::{Field as DF, Intent as D, Section},
    logic::{Arm, Field as LF, Intent as L, StepKind},
    *,
};
fn editor() -> Editor {
    let mut e = Editor::new(
        Workspace::new(Project::new([11; 32], "org.test.data", "Données").unwrap()).unwrap(),
    )
    .unwrap();
    e.intent(Intent::ToggleEdit).unwrap();
    e
}
fn data(e: &mut Editor, intent: D) {
    e.intent(Intent::Data(intent)).unwrap();
}
fn logic(e: &mut Editor, intent: L) {
    e.intent(Intent::Logic(intent)).unwrap();
}
fn paint(e: &Editor) {
    let mut scene = AppScene::default();
    let (_, counts) = allocations::measure(|| {
        let begin = e.publication(&mut scene).unwrap();
        for segment in 0..begin.segments {
            e.compose_segment(segment, &mut scene).unwrap();
            scene.validate().unwrap();
        }
    });
    assert_eq!(counts, allocations::Counts::default());
}
#[test]
fn providers_connections_memories_requests_and_nested_controllers_are_native_atomic_edits() {
    let mut e = editor();
    e.intent(Intent::Add(Component::Button)).unwrap();
    let button = e.selected().unwrap();
    data(&mut e, D::Section(Section::Providers));
    data(&mut e, D::New);
    data(&mut e, D::Set(DF::Name, Text::literal("API")));
    data(&mut e, D::Apply);
    assert_eq!(e.workspace().project().providers.len(), 2);
    data(&mut e, D::Section(Section::Connections));
    data(&mut e, D::New);
    let revision = e.workspace().project().revision;
    assert_eq!(e.intent(Intent::Data(D::Apply)), Err(Error::Invalid));
    assert_eq!(e.workspace().project().revision, revision);
    paint(&e);
    data(&mut e, D::Set(DF::Host, Text::literal("api.example.test")));
    data(&mut e, D::Apply);
    let connection = &e.workspace().project().connections[0];
    assert!(connection.tls);
    assert!(!connection.allow_cleartext);
    assert_eq!(connection.authentication, Authentication::None);
    data(&mut e, D::Section(Section::Memories));
    data(&mut e, D::New);
    data(&mut e, D::Set(DF::Initial, Text::literal("Initial")));
    data(&mut e, D::Cycle(DF::Persistent));
    data(&mut e, D::Apply);
    let memory = e.workspace().project().memories[0].id;
    data(&mut e, D::Section(Section::Requests));
    data(&mut e, D::New);
    data(&mut e, D::Set(DF::Path, Text::literal("/v1/data")));
    data(&mut e, D::Cycle(DF::Output));
    data(&mut e, D::Apply);
    assert_eq!(e.workspace().project().requests[0].output, Some(memory));
    assert!(!e.workspace().project().requests[0].mutation());
    e.intent(Intent::Panel(Panel::Logic)).unwrap();
    logic(&mut e, L::New);
    logic(
        &mut e,
        L::Set(LF::Name, Text::literal("Charger les données")),
    );
    logic(&mut e, L::Append(StepKind::Request));
    logic(&mut e, L::Append(StepKind::Delay));
    logic(&mut e, L::Set(LF::Delay, Text::literal("250")));
    logic(&mut e, L::Append(StepKind::Condition));
    logic(&mut e, L::OpenBranch(Arm::WhenTrue));
    logic(&mut e, L::Append(StepKind::Set));
    logic(&mut e, L::Set(LF::Value, Text::literal("Chargé")));
    logic(&mut e, L::BackBranch);
    logic(&mut e, L::Append(StepKind::Parallel));
    logic(&mut e, L::OpenBranch(Arm::Parallel));
    logic(&mut e, L::Append(StepKind::Request));
    assert_eq!(
        e.intent(Intent::Logic(L::Append(StepKind::Set))),
        Err(Error::Denied)
    );
    logic(&mut e, L::BackBranch);
    paint(&e);
    logic(&mut e, L::AssignSelectedNode);
    let p = e.workspace().project();
    assert_eq!(p.controllers.len(), 1);
    assert_eq!(p.controllers[0].steps.len(), 4);
    assert_eq!(
        p.nodes.iter().find(|n| n.id == button).unwrap().action,
        Some(p.controllers[0].id)
    );
    assert!(
        p.permissions().contains(Resource::Internet)
            && p.permissions().contains(Resource::Notifications)
    );
    validate::project(p).unwrap();
    let version = p.version;
    e.intent(Intent::NextVersion).unwrap();
    assert_eq!(e.workspace().project().version, version + 1);
    e.intent(Intent::Undo).unwrap();
    assert_eq!(e.workspace().project().version, version);
}
#[test]
fn structured_initial_values_are_edited_without_json_and_network_protocols_keep_explicit_tls() {
    let mut e = editor();
    data(&mut e, D::Section(Section::Memories));
    data(&mut e, D::New);
    data(&mut e, D::Cycle(DF::Type));
    data(&mut e, D::AppendValue);
    data(&mut e, D::Set(DF::Item, Text::literal("Premier")));
    data(&mut e, D::AppendValue);
    data(&mut e, D::Cycle(DF::ItemType));
    data(&mut e, D::Set(DF::Item, Text::literal("true")));
    data(&mut e, D::NextValue(-1));
    data(&mut e, D::Set(DF::Item, Text::literal("Modifié")));
    data(&mut e, D::Apply);
    assert_eq!(
        e.workspace().project().memories[0].initial,
        Value::Array(vec![Value::Text("Modifié".into()), Value::Boolean(true)])
    );
    for transport in [
        Transport::Http,
        Transport::WebSocket,
        Transport::Mqtt311,
        Transport::Mqtt5,
        Transport::Tcp,
        Transport::ModbusTcp,
    ] {
        data(&mut e, D::Section(Section::Connections));
        data(&mut e, D::New);
        data(&mut e, D::Set(DF::Host, Text::literal("192.0.2.1")));
        for _ in 0..[
            Transport::Http,
            Transport::WebSocket,
            Transport::Mqtt311,
            Transport::Mqtt5,
            Transport::Tcp,
            Transport::ModbusTcp,
        ]
        .iter()
        .position(|t| *t == transport)
        .unwrap()
        {
            data(&mut e, D::Cycle(DF::Transport));
        }
        if transport == Transport::ModbusTcp {
            assert_eq!(e.intent(Intent::Data(D::Apply)), Err(Error::Invalid));
            data(&mut e, D::Cycle(DF::Cleartext));
        }
        data(&mut e, D::Apply);
        assert_eq!(
            e.workspace()
                .project()
                .connections
                .last()
                .unwrap()
                .transport,
            transport
        );
    }
}
#[test]
fn every_data_field_and_controller_step_is_paged_with_zero_allocations_at_mobile_and_pc_sizes() {
    let mut e = editor();
    data(&mut e, D::Section(Section::Connections));
    data(&mut e, D::New);
    data(&mut e, D::Set(DF::Host, Text::literal("example.test")));
    data(&mut e, D::Apply);
    let connection = e.workspace().project().connections[0].id;
    data(&mut e, D::Section(Section::Memories));
    data(&mut e, D::New);
    data(&mut e, D::Apply);
    let memory = e.workspace().project().memories[0].id;
    data(&mut e, D::Section(Section::Requests));
    data(&mut e, D::New);
    data(&mut e, D::Apply);
    let request = e.workspace().project().requests[0].id;
    for (width, height) in [(320, 320), (320, 640), (960, 640), (1600, 1000)] {
        for hand in [Hand::Left, Hand::Right] {
            e.configure(
                ViewportMetrics {
                    width,
                    height,
                    revision: 2,
                    ..ViewportMetrics::legacy()
                },
                hand,
                true,
                1,
            )
            .unwrap();
            for (section, id) in [
                (Section::Connections, connection),
                (Section::Memories, memory),
                (Section::Requests, request),
            ] {
                data(&mut e, D::Section(section));
                data(&mut e, D::Select(id));
                for _ in 0..12 {
                    paint(&e);
                    e.intent(Intent::PageNodes(1)).unwrap();
                }
                e.handle(AppEvent::Activate(4000)).unwrap();
                paint(&e);
                data(&mut e, D::Cancel);
            }
            e.intent(Intent::Panel(Panel::Logic)).unwrap();
            logic(&mut e, L::New);
            for kind in [
                StepKind::Set,
                StepKind::Request,
                StepKind::Navigate,
                StepKind::Notify,
                StepKind::Delay,
                StepKind::Condition,
                StepKind::Parallel,
            ] {
                logic(&mut e, L::Append(kind));
                for _ in 0..5 {
                    paint(&e);
                    e.intent(Intent::PageNodes(1)).unwrap();
                }
                e.handle(AppEvent::Activate(5015)).unwrap();
                paint(&e);
                e.handle(AppEvent::Activate(5016)).unwrap();
            }
            logic(&mut e, L::Cancel);
        }
    }
}
#[test]
fn credential_configuration_exposes_only_exact_applied_connection_metadata() {
    let mut e = editor();
    data(&mut e, D::Section(Section::Connections));
    data(&mut e, D::New);
    data(&mut e, D::Set(DF::Host, Text::literal("api.example.test")));
    data(&mut e, D::Cycle(DF::Authentication));
    assert_eq!(
        e.intent(Intent::Data(D::ConfigureCredential)),
        Err(Error::Stale)
    );
    data(&mut e, D::Apply);
    let id = e.workspace().project().connections[0].id;
    data(&mut e, D::Select(id));
    assert_eq!(
        e.intent(Intent::Data(D::ConfigureCredential)).unwrap(),
        vec![Effect::ConfigureCredential {
            connection: id,
            slot: 1,
            kind: CredentialKind::Bearer
        }]
    );
    data(&mut e, D::Set(DF::Port, Text::literal("8443")));
    assert_eq!(
        e.intent(Intent::Data(D::ConfigureCredential)),
        Err(Error::Stale)
    );
    assert_eq!(e.workspace().project().connections[0].port, 443);
}
