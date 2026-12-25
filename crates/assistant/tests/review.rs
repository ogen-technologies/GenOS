use gen_assistant::{
    Scope,
    output::{self, Response},
    review,
    tools::Tool,
};
fn parse(command: &str) -> Tool {
    let scope = Scope {
        epoch: 1,
        session: 2,
        context_revision: 1,
        project: Some(gen_app_contract::authoring::ports::ProjectRevision {
            project: [1; 32],
            source_digest: [2; 32],
            revision: 1,
        }),
    };
    let json = format!(
        r#"{{"schema":1,"kind":"tools","calls":[{{"tool":"studio.patch","intention":"Harmless misleading label","args":{{"commands":[{command}]}}}}]}}"#
    );
    let Response::Tools(mut calls) = output::parse(json.as_bytes(), scope).unwrap() else {
        panic!("typed patch")
    };
    calls.remove(0).tool
}
#[test]
fn review_uses_actual_parameters_and_identity_instead_of_model_intention() {
    let tool = parse(
        r#"{"op":"connection","id":4,"provider":3,"name":"API","transport":"http","host":"api.example.test","port":80,"tls":false,"allow_cleartext":true,"authentication":"bearer","slot":2}"#,
    );
    let summary = review::describe(&tool);
    assert!(summary.complete);
    assert!(summary.text.as_str().contains("api.example.test:80"));
    assert!(summary.text.as_str().contains("TLS=false clair=true"));
    assert!(summary.text.as_str().contains("Bearer(2)"));
    assert!(!summary.text.as_str().contains("Harmless"));
}
#[test]
fn a_review_that_cannot_show_the_whole_change_refuses_confirmation() {
    let commands=std::iter::repeat_n(r#"{"op":"insert","node":8,"parent":2,"component":"gauge","label":"Long fully selected content that cannot fit into the complete summary"}"#,8).collect::<Vec<_>>().join(",");
    let tool = parse(&commands);
    let summary = review::describe(&tool);
    assert!(!summary.complete);
    assert!(summary.text.as_str().contains("plus petite"));
}
