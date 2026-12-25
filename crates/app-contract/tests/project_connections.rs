use gen_app_contract::{
    AppError, AppId, Text, project_connections::*, project_credentials::Kind,
    project_review::Transport,
};
fn request(command: Command) -> Request {
    Request {
        id: 1,
        epoch: 4,
        application: AppId([0x83; 32]),
        artifact: [2; 32],
        command,
    }
}
fn entry() -> Entry {
    Entry {
        connection: 7,
        name: Text::literal("Service"),
        host: Text::literal("api.example.invalid"),
        port: 443,
        transport: Transport::Http,
        tls: true,
        requires_credential: true,
        credential: Some(Kind::Bearer),
    }
}
#[test]
fn discovery_is_not_a_mutation_epoch_or_a_slot_grant() {
    assert!(
        Request {
            epoch: 0,
            ..request(Command::List { page: 0 })
        }
        .validate()
        .is_ok()
    );
    assert_eq!(
        Request {
            epoch: 0,
            ..request(Command::Configure { connection: 7 })
        }
        .validate(),
        Err(AppError::Invalid)
    );
    assert_eq!(
        request(Command::List { page: PAGES }).validate(),
        Err(AppError::Invalid)
    );
    assert_eq!(
        request(Command::Configure { connection: 0 }).validate(),
        Err(AppError::Invalid)
    );
    assert_eq!(
        Request {
            application: AppId::Notes,
            ..request(Command::List { page: 0 })
        }
        .validate(),
        Err(AppError::Invalid)
    );
    assert!(core::mem::size_of::<Projection>() <= 4096);
}
#[test]
fn projection_rejects_sparse_duplicate_and_unsupported_private_access() {
    let mut p = Projection {
        request: request(Command::List { page: 0 }),
        service_epoch: 4,
        version: 1,
        page_count: 1,
        items: [None; PAGE],
        error: None,
    };
    p.items[0] = Some(entry());
    assert!(p.validate().is_ok());
    p.items[1] = p.items[0];
    assert_eq!(p.validate(), Err(AppError::Invalid));
    p.items[1] = None;
    p.items[2] = Some(Entry {
        connection: 8,
        ..entry()
    });
    assert_eq!(p.validate(), Err(AppError::Invalid));
    p.items[2] = None;
    p.items[0].as_mut().unwrap().tls = false;
    assert_eq!(p.validate(), Err(AppError::Invalid));
    p.items[0] = Some(Entry {
        transport: Transport::Mqtt311,
        ..entry()
    });
    assert_eq!(p.validate(), Err(AppError::Invalid));
    p.items[0] = Some(entry());
    p.page_count = 2;
    assert_eq!(p.validate(), Err(AppError::Invalid));
}
#[test]
fn failure_has_no_successful_page_or_reusable_prompt_receipt() {
    let r = request(Command::Configure { connection: 7 });
    let mut p = Projection::failure(r, AppError::StaleInstance);
    assert!(p.validate().is_ok());
    p.items[0] = Some(entry());
    assert_eq!(p.validate(), Err(AppError::Invalid));
}
