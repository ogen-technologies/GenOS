use gen_app_contract::Text;
use gen_project_runtime::{Quality, Session, persistence::SESSION_BYTES};
use gen_studio::{Id, Memory, Project, Value, ValueType, compile::Program};
fn project(count: usize, persistent: bool) -> Project {
    let mut p = Project::new([0x41; 32], "org.test.memory-budget", "Memory").unwrap();
    for i in 0..count {
        p.memories.push(Memory {
            id: Id(4 + i as u32),
            provider: Id(3),
            name: Text::literal("Memory"),
            kind: ValueType::Text,
            initial: Value::Text(String::new()),
            persistent,
        });
    }
    p.serial = 3 + count as u32;
    p
}
#[test]
fn restore_is_atomic_persistent_only_and_snapshot_roundtrips() {
    let p = project(3, true);
    let mut session = Session::new(Program::compile(p.clone()).unwrap(), 1, 1, false).unwrap();
    let before = session.retained_bytes();
    assert!(
        session
            .restore(
                &[
                    (Id(4), Value::Text("private restored data".into())),
                    (Id(5), Value::Integer(7))
                ],
                1
            )
            .is_err()
    );
    assert_eq!(
        session.value(Id(4)).unwrap().value,
        Value::Text(String::new())
    );
    assert_eq!(session.value(Id(4)).unwrap().quality, Quality::Initial);
    assert_eq!(session.retained_bytes(), before);
    session
        .restore(&[(Id(4), Value::Text("private restored data".into()))], 1)
        .unwrap();
    let values = session.persist_values().unwrap();
    assert_eq!(values.len(), 3);
    let bytes = gen_studio::codec::values::encode(&p, &values).unwrap();
    assert_eq!(session.persistent_bytes(), bytes.len());
    assert_eq!(
        gen_studio::codec::values::decode(&p, &bytes).unwrap(),
        values
    );
    assert!(session.restore(&values, 2).is_err());
}
#[test]
fn aggregate_values_cannot_grow_past_four_mib_and_rejection_preserves_old_state() {
    let mut session =
        Session::new(Program::compile(project(80, false)).unwrap(), 1, 1, false).unwrap();
    let mut denied = false;
    for i in 0..80 {
        let id = Id(4 + i);
        let before = session.retained_bytes();
        let result = session.set(id, Value::Text("x".repeat(60000)), u64::from(i));
        if result.is_err() {
            assert_eq!(session.retained_bytes(), before);
            assert_eq!(session.value(id).unwrap().value, Value::Text(String::new()));
            denied = true;
            break;
        }
        while session.take_event().is_some() {}
        assert!(session.retained_bytes() <= SESSION_BYTES);
    }
    assert!(denied);
}
#[test]
fn persistent_snapshot_capacity_is_admitted_before_mutation() {
    let mut session =
        Session::new(Program::compile(project(25, true)).unwrap(), 1, 1, false).unwrap();
    let mut denied = false;
    for i in 0..25 {
        let id = Id(4 + i);
        let before = session.persistent_bytes();
        if session
            .set(id, Value::Text("x".repeat(60000)), u64::from(i))
            .is_err()
        {
            assert_eq!(session.persistent_bytes(), before);
            assert_eq!(session.value(id).unwrap().value, Value::Text(String::new()));
            denied = true;
            break;
        }
        while session.take_event().is_some() {}
        assert!(session.persistent_bytes() <= gen_studio::DOCUMENT_BYTES);
    }
    assert!(denied);
}
