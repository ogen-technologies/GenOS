use gen_app_contract::Text;
use gen_studio::{compile::Program, expression::Expression, *};

fn project() -> Project {
    Project::new([7; 32], "dev.example.instrument", "Instrument").unwrap()
}
fn label(id: u32, parent: u32) -> Node {
    Node {
        id: Id(id),
        parent: Some(Id(parent)),
        placement: Placement::Flow {
            weight: 1,
            minimum: [48, 48],
        },
        component: Component::Text,
        label: Text::new("Température").unwrap(),
        properties: vec![(
            Property::Content,
            Binding::Constant(Value::Text("21 °C".into())),
        )],
        action: None,
    }
}
#[test]
fn edits_are_atomic_revision_checked_and_undo_does_not_recycle_identity() {
    let mut w = Workspace::new(project()).unwrap();
    assert_eq!(w.apply(1, &[Command::Insert(label(4, 2))]), Ok(2));
    let before = w.project().clone();
    assert_eq!(
        w.apply(
            2,
            &[
                Command::SetLabel {
                    node: Id(4),
                    label: Text::new("À conserver").unwrap()
                },
                Command::Insert(label(5, 999))
            ]
        ),
        Err(Error::Missing(Id(999)))
    );
    assert_eq!(w.project(), &before);
    assert_eq!(w.apply(1, &[Command::Remove(Id(4))]), Err(Error::Stale));
    w.undo(2).unwrap();
    assert_eq!(w.project().nodes.len(), 1);
    assert_eq!(w.project().next_id(), Ok(Id(5)));
    w.redo(3).unwrap();
    assert_eq!(w.project().nodes.len(), 2);
    w.apply(4, &[Command::Remove(Id(4))]).unwrap();
    assert_eq!(
        w.apply(5, &[Command::Insert(label(4, 2))]),
        Err(Error::Duplicate(Id(4)))
    );
}
#[test]
fn canonical_source_and_executable_roundtrip_preserve_falsy_and_nested_values() {
    let mut p = project();
    p.serial = 4;
    p.memories.push(Memory {
        id: Id(4),
        provider: Id(3),
        name: Text::new("Valeurs").unwrap(),
        kind: ValueType::Any,
        initial: Value::Object(vec![
            ("off".into(), Value::Boolean(false)),
            ("zero".into(), Value::Integer(0)),
            ("empty".into(), Value::Text(String::new())),
            ("absent".into(), Value::Null),
        ]),
        persistent: true,
    });
    let source = codec::encode(&p).unwrap();
    assert_eq!(codec::decode(&source).unwrap(), p);
    assert_eq!(
        codec::encode(&codec::decode(&source).unwrap()).unwrap(),
        source
    );
    let program = Program::compile(p.clone()).unwrap();
    let executable = program.encode().unwrap();
    assert_eq!(Program::decode(&executable).unwrap().project(), &p);
    assert!(Program::decode(&source).is_err());
    assert!(codec::decode(&executable).is_err());
    for end in 0..source.len() {
        assert!(codec::decode(&source[..end]).is_err());
    }
    let mut trailing = source.clone();
    trailing.push(0);
    assert!(codec::decode(&trailing).is_err());
}
#[test]
fn malformed_documents_fail_without_mutating_a_valid_workspace() {
    let mut p = project();
    p.serial = 5;
    p.nodes.push(label(4, 5));
    let mut parent = label(5, 4);
    parent.component = Component::Container(Layout::Flow {
        axis: Axis::Column,
        gap: 12,
        padding: 0,
    });
    p.nodes.push(parent);
    assert!(validate::project(&p).is_err());
    let mut p = project();
    p.serial = 4;
    p.nodes.push(label(4, 2));
    p.nodes[1].properties.push((
        Property::Value,
        Binding::Source {
            memory: Id(900),
            path: vec![],
        },
    ));
    assert_eq!(validate::project(&p), Err(Error::Missing(Id(900))));
    let mut p = project();
    p.serial = 4;
    p.memories.push(Memory {
        id: Id(4),
        provider: Id(3),
        name: Text::new("Contact").unwrap(),
        kind: ValueType::Integer,
        initial: Value::Boolean(false),
        persistent: false,
    });
    assert_eq!(validate::project(&p), Err(Error::Type));
}
#[test]
fn checked_formulas_are_compiled_once_and_refuse_code_and_overflow() {
    let e = Expression::compile("($4 + 2) * 3 == 21 && !false").unwrap();
    assert_eq!(e.dependencies(), &[Id(4)]);
    assert_eq!(
        e.evaluate(|_| Ok(Value::Integer(5))),
        Ok(Value::Boolean(true))
    );
    assert_eq!(
        Expression::compile("1 / 8")
            .unwrap()
            .evaluate(|_| Err(Error::Invalid)),
        Ok(Value::Decimal(125_000))
    );
    for source in [
        "eval(1)",
        "process.exit()",
        "$0",
        "1; 2",
        "1e999",
        "1 +",
        "\"unterminated",
    ] {
        assert!(Expression::compile(source).is_err(), "{source}");
    }
    assert_eq!(
        Expression::compile("9223372036854775807 + 1")
            .unwrap()
            .evaluate(|_| Err(Error::Invalid)),
        Err(Error::Arithmetic)
    );
    assert_eq!(
        Expression::compile("1 / 0")
            .unwrap()
            .evaluate(|_| Err(Error::Invalid)),
        Err(Error::Arithmetic)
    );
}
#[test]
fn connections_own_their_credentials_and_transport_security() {
    let mut p = project();
    p.serial = 4;
    p.connections.push(Connection {
        id: Id(4),
        provider: Id(3),
        name: Text::new("API").unwrap(),
        transport: Transport::Http,
        host: Text::new("api.example.org").unwrap(),
        port: 443,
        tls: true,
        allow_cleartext: false,
        authentication: Authentication::Bearer(1),
    });
    validate::project(&p).unwrap();
    p.connections[0].tls = false;
    p.connections[0].allow_cleartext = true;
    assert_eq!(validate::project(&p), Err(Error::Denied));
    p.connections[0].authentication = Authentication::None;
    validate::project(&p).unwrap();
    p.connections[0].allow_cleartext = false;
    assert!(validate::project(&p).is_err());
}
#[test]
fn controller_cycles_and_duplicate_parallel_effects_are_rejected() {
    let mut p = project();
    p.serial = 5;
    p.controllers.push(Controller {
        id: Id(4),
        provider: Id(3),
        name: Text::new("A").unwrap(),
        steps: vec![Step::Call(Id(5))],
    });
    p.controllers.push(Controller {
        id: Id(5),
        provider: Id(3),
        name: Text::new("B").unwrap(),
        steps: vec![Step::Call(Id(4))],
    });
    assert_eq!(validate::project(&p), Err(Error::Cycle(Id(4))));
    p.controllers[1].steps = vec![Step::Delay(500)];
    validate::project(&p).unwrap();
    p.controllers[0].steps = vec![Step::Parallel(vec![Step::Call(Id(5))])];
    assert!(validate::project(&p).is_err());
}
#[test]
fn history_is_bounded_and_redo_is_invalidated_only_after_successful_edit() {
    let mut w = Workspace::new(project()).unwrap();
    for _ in 0..80 {
        let rev = w.project().revision;
        w.apply(
            rev,
            &[Command::Rename(Text::new("Nouvelle version").unwrap())],
        )
        .unwrap();
    }
    assert!(w.history_bytes() <= HISTORY_BYTES);
    for _ in 0..HISTORY_ENTRIES {
        w.undo(w.project().revision).unwrap();
    }
    assert!(!w.can_undo());
    assert!(w.can_redo());
    assert!(
        w.apply(w.project().revision, &[Command::Insert(label(2, 2))])
            .is_err()
    );
    assert!(w.can_redo());
    w.apply(
        w.project().revision,
        &[Command::Rename(Text::new("Actuelle").unwrap())],
    )
    .unwrap();
    assert!(!w.can_redo());
}
