#[path = "../../ui/tests/support/allocations.rs"]
mod allocations;
#[global_allocator]
static ALLOCATOR: allocations::CountingAllocator = allocations::CountingAllocator;
use gen_studio::{Error, Id, Value, expression::Expression};
use std::borrow::Cow;
#[test]
fn borrowed_evaluation_matches_owned_results_and_errors_without_cloning_text_arrays() {
    let values = [
        Value::Array(vec![
            Value::Text("donnée privée longue".repeat(200)),
            Value::Integer(3),
        ]),
        Value::Array(vec![
            Value::Text("donnée privée longue".repeat(200)),
            Value::Decimal(3_000_000),
        ]),
        Value::Text("ok".into()),
        Value::Integer(i64::MAX),
        Value::Integer(3),
        Value::Integer(12),
        Value::Object(vec![
            ("a".into(), Value::Integer(1)),
            ("b".into(), Value::Integer(2)),
        ]),
        Value::Object(vec![
            ("b".into(), Value::Integer(2)),
            ("a".into(), Value::Integer(1)),
        ]),
    ];
    for source in [
        "$4",
        "$4 == $5",
        "$6 == \"ok\"",
        "($8 == 3.0) && !false",
        "$7 + 1",
        "$9 / 0",
        "$6 + 1",
        "$10 == $11",
        "\"constante\"",
    ] {
        let expression = Expression::compile(source).unwrap();
        let owned = expression.evaluate(|id| {
            values
                .get(id.0 as usize - 4)
                .cloned()
                .ok_or(Error::Missing(id))
        });
        let (borrowed, counts) = allocations::measure(|| {
            expression
                .evaluate_borrowed(|id| values.get(id.0 as usize - 4).ok_or(Error::Missing(id)))
        });
        assert_eq!(counts, allocations::Counts::default(), "{source}");
        assert_eq!(borrowed.map(Cow::into_owned), owned, "{source}");
    }
    let expression = Expression::compile("$4").unwrap();
    assert!(matches!(
        expression.evaluate_borrowed(|_| Ok(&values[0])).unwrap(),
        Cow::Borrowed(_)
    ));
    assert!(
        matches!(&values[0],Value::Array(v)if matches!(&v[0],Value::Text(s)if s.starts_with("donnée")))
    );
}
#[test]
fn numeric_equality_is_scaled_in_i128_and_object_order_is_preserved() {
    for (a, b, expected) in [
        (Value::Integer(3), Value::Decimal(3_000_000), true),
        (Value::Integer(i64::MAX), Value::Decimal(i64::MAX), false),
        (Value::Integer(i64::MIN), Value::Decimal(i64::MIN), false),
        (
            Value::Array(vec![Value::Integer(1)]),
            Value::Array(vec![Value::Decimal(1_000_000)]),
            true,
        ),
    ] {
        let expression = Expression::compile("$1 == $2").unwrap();
        let result = expression
            .evaluate_borrowed(|id| Ok(if id == Id(1) { &a } else { &b }))
            .unwrap();
        assert_eq!(result.as_ref(), &Value::Boolean(expected));
        assert_eq!(
            expression
                .evaluate(|id| Ok(if id == Id(1) { a.clone() } else { b.clone() }))
                .unwrap(),
            Value::Boolean(expected)
        );
    }
    let value = Value::Integer(i64::MIN);
    let expression = Expression::compile("-$1").unwrap();
    assert_eq!(
        expression.evaluate_borrowed(|_| Ok(&value)),
        Err(Error::Arithmetic)
    );
}
