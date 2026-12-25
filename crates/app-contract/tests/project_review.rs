use gen_app_contract::{
    AppId, Text,
    project_review::{Review, Transport},
};
fn review() -> Review {
    Review {
        token: 1,
        epoch: 2,
        app: AppId::Notes,
        project_revision: 3,
        request_id: 4,
        host: Text::literal("api.example.invalid"),
        port: 443,
        transport: Transport::Http,
        tls: true,
        operation: Text::literal("Publier une valeur"),
        input_summary: Text::literal("Nombre · 8 octets"),
    }
}
#[test]
fn review_is_bounded_and_contains_no_url_header_or_executable_request() {
    let mut value = review();
    assert!(value.validate().is_ok());
    assert!(core::mem::size_of::<Review>() <= 640);
    for host in [
        "user:password@host",
        "host/path",
        "host?token=secret",
        "host#fragment",
        "host\nspoof",
        "host secret",
    ] {
        value.host = Text::literal(host);
        assert!(value.validate().is_err());
    }
    value.host = Text::literal("[2001:db8::1]");
    assert!(value.validate().is_ok());
    value.operation = Text::literal("Action\nAutoriser");
    assert!(value.validate().is_err());
}
#[test]
fn retirement_clears_owned_metadata_and_makes_the_projection_invalid() {
    let mut value = review();
    value.clear();
    assert!(value.host.is_empty());
    assert!(value.operation.is_empty());
    assert!(value.input_summary.is_empty());
    assert!(value.validate().is_err());
}
