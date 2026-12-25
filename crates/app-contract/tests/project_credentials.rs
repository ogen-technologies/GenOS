use gen_app_contract::{
    AppError, AppId, AppInstanceId, Subject, Text,
    project_credentials::{Kind, Request, Scope},
    project_review::Transport,
};
fn request() -> Request {
    Request {
        token: 1,
        scope: Scope {
            application: AppId::Studio,
            instance: AppInstanceId {
                subject: Subject::Notes,
                generation: 1,
            },
            epoch: 2,
            project: [1; 32],
            revision: 2,
            connection: 4,
            slot: 7,
        },
        kind: Kind::Basic,
        host: Text::literal("example.invalid"),
        port: 443,
        transport: Transport::Http,
        stored_revision: 0,
    }
}
#[test]
fn metadata_rejects_unbound_scopes_and_unsupported_credential_protocols() {
    let r = request();
    assert_eq!(r.validate(), Ok(()));
    let mut x = r.clone();
    x.scope.slot = 0;
    assert_eq!(x.validate(), Err(AppError::Invalid));
    let mut x = r.clone();
    x.scope.epoch = 0;
    assert!(x.validate().is_err());
    let mut x = r.clone();
    x.host = Text::literal("example.invalid\r\nx-header");
    assert!(x.validate().is_err());
    let mut x = r;
    x.kind = Kind::Bearer;
    x.transport = Transport::Mqtt5;
    assert!(x.validate().is_err());
}
#[test]
fn private_input_policy_is_bounded_and_never_repairs_or_truncates_credentials() {
    use gen_app_contract::project_credentials::validate_input;
    assert_eq!(validate_input(Kind::Bearer, b"", b"opaque-token"), Ok(()));
    assert_eq!(
        validate_input(Kind::Bearer, b"", b"opaque token"),
        Err(AppError::Invalid)
    );
    assert_eq!(
        validate_input(Kind::Basic, b"user:name", b"secret"),
        Err(AppError::Invalid)
    );
    assert_eq!(
        validate_input(Kind::Basic, b"user", b"secret\r\nx"),
        Err(AppError::Invalid)
    );
    assert_eq!(
        validate_input(Kind::Bearer, b"", &[b'a'; 1025]),
        Err(AppError::Capacity)
    );
    assert_eq!(validate_input(Kind::Basic, b"user", b""), Ok(()));
}
