use gen_assistant::{Domain, Error, Role, schema, tools};
#[test]
fn every_admitted_role_schema_is_valid_json_bounded_and_contains_exact_catalogue() {
    for role in [Role::Router, Role::Os, Role::Studio, Role::Reviewer] {
        for domain in [Domain::Both, Domain::Os, Domain::Studio] {
            let mut bytes = vec![0xaa; schema::SCHEMA_BYTES];
            if matches!(
                (domain, role),
                (Domain::Os, Role::Studio | Role::Reviewer) | (Domain::Studio, Role::Os)
            ) {
                assert_eq!(schema::encode(role, domain, &mut bytes), Err(Error::Denied));
                assert!(bytes.iter().all(|byte| *byte == 0));
                continue;
            }
            let n = schema::encode(role, domain, &mut bytes).unwrap();
            assert!(n <= schema::SCHEMA_BYTES);
            let value: serde_json::Value = serde_json::from_slice(&bytes[..n]).unwrap();
            let calls = value["oneOf"][2]["properties"]["calls"]["items"]["oneOf"]
                .as_array()
                .unwrap();
            let names: Vec<_> = calls
                .iter()
                .map(|call| call["properties"]["tool"]["const"].as_str().unwrap())
                .collect();
            assert_eq!(
                names,
                tools::catalogue(role, domain)
                    .map(|tool| tool.name)
                    .collect::<Vec<_>>()
            );
            for call in calls {
                assert_eq!(call["additionalProperties"], false);
                assert_eq!(
                    call["required"],
                    serde_json::json!(["tool", "intention", "args"])
                );
            }
        }
    }
}
#[test]
fn schema_capacity_failure_erases_a_partially_written_scratch() {
    let mut bytes = [0xaa; 1024];
    assert_eq!(
        schema::encode(Role::Studio, Domain::Studio, &mut bytes),
        Err(Error::Capacity)
    );
    assert!(bytes.iter().all(|byte| *byte == 0));
}

#[test]
fn change_phase_grammar_excludes_done_until_the_controller_observes_a_commit() {
    for may_finish in [false, true] {
        let mut bytes = vec![0; schema::SCHEMA_BYTES];
        let n = schema::encode_phase(Role::Studio, Domain::Studio, may_finish, &mut bytes).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes[..n]).unwrap();
        let kinds: Vec<_> = value["oneOf"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["properties"]["kind"]["const"].as_str().unwrap())
            .collect();
        assert_eq!(kinds.contains(&"done"), may_finish);
        assert!(kinds.contains(&"tools"));
        assert!(kinds.contains(&"delegate"));
    }
}
