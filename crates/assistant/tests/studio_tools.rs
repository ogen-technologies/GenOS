use gen_app_contract::authoring::ports::ProjectRevision;
use gen_assistant::{
    Scope,
    output::{self, Response},
    tools::Tool,
};
use gen_studio::{self as studio, Command};
fn scope() -> Scope {
    Scope {
        epoch: 1,
        session: 2,
        context_revision: 1,
        project: Some(ProjectRevision {
            project: [1; 32],
            source_digest: [2; 32],
            revision: 1,
        }),
    }
}
fn response(commands: &str) -> String {
    format!(
        r#"{{"schema":1,"kind":"tools","calls":[{{"tool":"studio.patch","intention":"Update selected industrial project","args":{{"commands":[{commands}]}}}}]}}"#
    )
}
#[test]
fn industrial_provider_connection_request_memory_controller_and_binding_use_real_studio_commands() {
    let commands = r#"
      {"op":"provider","id":3,"name":"Industrial"},
      {"op":"connection","id":4,"provider":3,"name":"API","transport":"http","host":"api.example.test","port":443,"tls":true,"allow_cleartext":false,"authentication":"none"},
      {"op":"memory","id":5,"provider":3,"name":"Reading","kind":"integer","persistent":false,"initial":0},
      {"op":"request","id":6,"connection":4,"kind":"http","timeout_ms":1000,"output":5,"method":"get","path":"/reading"},
      {"op":"controller","id":7,"provider":3,"name":"Read","steps":[{"op":"request","request":6}]},
      {"op":"insert","node":8,"parent":2,"component":"gauge","label":"Reading"},
      {"op":"binding","node":8,"property":"value","source":5},
      {"op":"action","node":8,"action":7}
    "#;
    let value = response(commands);
    let Response::Tools(calls) = output::parse(value.as_bytes(), scope()).unwrap() else {
        panic!("typed tools")
    };
    let Tool::StudioPatch { commands, .. } = &calls[0].tool else {
        panic!("patch")
    };
    assert!(matches!(&commands[0], Command::SetProvider(_)));
    assert!(matches!(&commands[4], Command::SetController(_)));
    let project = studio::Project::new([1; 32], "org.example.industrial", "Industrial").unwrap();
    let mut workspace = studio::Workspace::new(project).unwrap();
    assert_eq!(workspace.apply(1, commands), Ok(2));
    let project = workspace.project();
    assert_eq!(project.connections.len(), 1);
    assert_eq!(project.memories.len(), 1);
    assert_eq!(project.controllers.len(), 1);
    assert_eq!(project.requests.len(), 1);
    assert_eq!(project.providers.len(), 1);
    assert!(
        project
            .permissions()
            .contains(gen_app_contract::Resource::Internet)
    );
}
#[test]
fn credentials_are_only_logical_slots_and_raw_secrets_or_confused_protocol_fields_are_rejected() {
    let valid = r#"{"op":"connection","id":4,"provider":3,"name":"API","transport":"http","host":"api.example.test","port":443,"tls":true,"allow_cleartext":false,"authentication":"bearer","slot":1}"#;
    assert!(output::parse(response(valid).as_bytes(), scope()).is_ok());
    for bad in [
        valid.replace("\"slot\":1", "\"slot\":0"),
        valid.replace("\"slot\":1", "\"token\":\"private\""),
        valid.replace("\"slot\":1", "\"password\":\"private\""),
        valid.replace("\"tls\":true", "\"tls\":false"),
    ] {
        assert!(output::parse(response(&bad).as_bytes(), scope()).is_err());
    }
    let wrong = r#"{"op":"request","id":6,"connection":4,"kind":"http","timeout_ms":1000,"method":"get","topic":"not a path"}"#;
    assert!(output::parse(response(wrong).as_bytes(), scope()).is_err());
}
#[test]
fn all_protocol_request_shapes_are_typed_and_unknown_framing_is_rejected() {
    for shape in [
        r#""kind":"websocket","path":"/stream","subscribe":true"#,
        r#""kind":"mqtt","topic":"factory/reading","qos":1,"subscribe":true,"retain":false"#,
        r#""kind":"tcp","framing":"fixed","length":16"#,
        r#""kind":"tcp","framing":"length-prefixed","prefix_bytes":2,"little_endian":false"#,
        r#""kind":"modbus","unit":1,"function":3,"address":0,"count":10"#,
    ] {
        let command =
            format!(r#"{{"op":"request","id":6,"connection":4,"timeout_ms":1000,{shape}}}"#);
        assert!(
            output::parse(response(&command).as_bytes(), scope()).is_ok(),
            "{shape}"
        );
    }
    let bad = r#"{"op":"request","id":6,"connection":4,"timeout_ms":1000,"kind":"tcp","framing":"eval","length":16}"#;
    assert!(output::parse(response(bad).as_bytes(), scope()).is_err());
}
#[test]
fn checked_expressions_millionths_and_flat_control_flow_are_data_not_general_code() {
    for command in [
        r#"{"op":"memory","id":5,"provider":3,"name":"Temperature","kind":"decimal","persistent":false,"initial_millionths":23500000}"#,
        r#"{"op":"binding","node":2,"property":"value","formula":"$5 * 2"}"#,
        r#"{"op":"controller","id":7,"provider":3,"name":"Logic","steps":[{"op":"if","value":true,"when_true":8,"when_false":9},{"op":"parallel","first":8,"second":9}]}"#,
    ] {
        assert!(
            output::parse(response(command).as_bytes(), scope()).is_ok(),
            "{command}"
        );
    }
    for command in [
        r#"{"op":"binding","node":2,"property":"value","formula":"system(\"rm\")"}"#,
        r#"{"op":"memory","id":5,"provider":3,"name":"Temperature","kind":"decimal","persistent":false,"initial":23.5}"#,
        r#"{"op":"controller","id":7,"provider":3,"name":"Logic","steps":[{"op":"exec","value":"arbitrary code"}]}"#,
    ] {
        assert!(output::parse(response(command).as_bytes(), scope()).is_err());
    }
}
#[test]
fn container_data_duplicate_keys_and_oversized_controllers_are_rejected() {
    let command = r#"{"op":"memory","id":5,"provider":3,"name":"Data","kind":"object","persistent":false,"initial":{"a":1,"a":2}}"#;
    assert!(output::parse(response(command).as_bytes(), scope()).is_err());
    let command = r#"{"op":"memory","id":5,"provider":3,"name":"Data","kind":"object","persistent":false,"initial":{"a":1,"b":false}}"#;
    assert!(output::parse(response(command).as_bytes(), scope()).is_ok());
    let steps = std::iter::repeat_n(r#"{"op":"delay","ms":1}"#, 17)
        .collect::<Vec<_>>()
        .join(",");
    let command =
        format!(r#"{{"op":"controller","id":7,"provider":3,"name":"Logic","steps":[{steps}]}}"#);
    assert!(output::parse(response(&command).as_bytes(), scope()).is_err());
}

#[test]
fn null_constants_remain_explicit_and_source_paths_are_bounded_data() {
    for command in [
        r#"{"op":"binding","node":2,"property":"value","value":null}"#,
        r#"{"op":"binding","node":2,"property":"value","source":5,"source_path":"reading.temperature"}"#,
        r#"{"op":"controller","id":7,"provider":3,"name":"Logic","steps":[{"op":"set","memory":5,"value":null}]}"#,
    ] {
        assert!(
            output::parse(response(command).as_bytes(), scope()).is_ok(),
            "{command}"
        );
    }
    for command in [
        r#"{"op":"binding","node":2,"property":"value","value":null,"source":5}"#,
        r#"{"op":"binding","node":2,"property":"value","source_path":"reading.temperature"}"#,
        r#"{"op":"binding","node":2,"property":"value","source":5,"source_path":"reading..temperature"}"#,
        r#"{"op":"binding","node":2,"property":"value","source":5,"source_path":"a.b.c.d.e.f.g.h.i"}"#,
        r#"{"op":"memory","id":5,"provider":3,"name":"Data","kind":"any","persistent":false,"initial":null,"initial_millionths":1}"#,
    ] {
        assert!(
            output::parse(response(command).as_bytes(), scope()).is_err(),
            "{command}"
        );
    }
}
