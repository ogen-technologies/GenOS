use gen_app_contract::Text;
use gen_studio::{Error, Id, Memory, Project, Value, ValueType, codec::values};
fn project() -> Project {
    let mut p = Project::new([0x51; 32], "org.test.values", "Values").unwrap();
    p.memories.push(Memory {
        id: Id(4),
        provider: Id(3),
        name: Text::literal("Memory"),
        kind: ValueType::Any,
        initial: Value::Null,
        persistent: true,
    });
    p.serial = 4;
    p
}
#[test]
fn every_value_kind_has_exact_wire_length_and_no_loss() {
    let p = project();
    for v in [
        Value::Null,
        Value::Boolean(true),
        Value::Integer(i64::MIN),
        Value::Decimal(-1_234_567),
        Value::Text("private \"utf8 é\"".into()),
        Value::Array(vec![Value::Integer(2), Value::Null]),
        Value::Object(vec![("key".into(), Value::Text("data".into()))]),
    ] {
        let input = vec![(Id(4), v)];
        let bytes = values::encode(&p, &input).unwrap();
        assert_eq!(
            bytes.len(),
            46 + values::value_encoded_bytes(&input[0].1).unwrap()
        );
        assert_eq!(values::decode(&p, &bytes).unwrap(), input);
        for n in 0..bytes.len() {
            assert!(values::decode(&p, &bytes[..n]).is_err());
        }
        let mut trailing = bytes.to_vec();
        trailing.push(0);
        assert!(values::decode(&p, &trailing).is_err());
    }
}
#[test]
fn snapshots_refuse_foreign_project_duplicates_transient_or_missing_ids() {
    let p = project();
    let mut values = vec![(Id(4), Value::Integer(1))];
    let bytes = values::encode(&p, &values).unwrap();
    let mut foreign = p.clone();
    foreign.id[0] ^= 1;
    assert_eq!(values::decode(&foreign, &bytes), Err(Error::Invalid));
    values.push((Id(4), Value::Integer(2)));
    assert!(values::encode(&p, &values).is_err());
    assert!(values::encode(&p, &[]).is_err());
    let mut transient = p.clone();
    transient.memories[0].persistent = false;
    assert!(values::decode(&transient, &bytes).is_err());
}
