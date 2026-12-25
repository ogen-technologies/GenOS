use gen_app_contract::*;
use gen_apps::ApplicationManager;
use gen_runtime::volatile::VolatileStorage;
#[test]
fn session_storage_is_owner_scoped_bounded_revoked_and_explicitly_erased() {
    let mut m = ApplicationManager::new();
    m.trusted_policy_mut().set_locked(false, 0).unwrap();
    let notes = m.launch(AppId::Notes, 1).unwrap();
    let contacts = m.launch(AppId::Contacts, 1).unwrap();
    let mut store = VolatileStorage::default();
    store.write_private(&m, notes, 0, b"secret").unwrap();
    assert_eq!(store.read_private(&m, contacts, 0), Err(AppError::NotFound));
    m.close(AppId::Notes, 2).unwrap();
    assert!(store.read_private(&m, notes, 0).is_err());
    let reopened = m.launch(AppId::Notes, 3).unwrap();
    assert_eq!(
        &**store.read_private(&m, reopened, 0).as_ref().unwrap(),
        b"secret"
    );
    assert!(store.write_private(&m, reopened, 32, b"no").is_err());
    assert!(store.write_private(&m, reopened, 0, &[0; 4097]).is_err());
    m.trusted_policy_mut().set_locked(true, 4).unwrap();
    assert_eq!(store.read_private(&m, reopened, 0), Err(AppError::Locked));
    store.clear();
    m.trusted_policy_mut().set_locked(false, 5).unwrap();
    assert_eq!(store.read_private(&m, reopened, 0), Err(AppError::NotFound));
}

#[test]
fn diskless_hub_shares_local_owners_but_cannot_bypass_lock_or_persist_favorites() {
    use gen_app_contract::{
        communication::{Command, ComposeTarget, ContactId},
        local_data::{BYTES, Record},
    };
    let mut m = ApplicationManager::new();
    m.trusted_policy_mut().set_locked(false, 0).unwrap();
    let contacts = m.launch(AppId::Contacts, 1).unwrap();
    let mut record = Record::empty();
    record.contacts[0] = [Text::literal("Local"), Text::literal("+123")];
    let mut bytes = [0; BYTES];
    let n = record.encode(4, &mut bytes).unwrap();
    let mut store = VolatileStorage::default();
    store.write_private(&m, contacts, 0, &bytes[..n]).unwrap();
    assert_eq!(
        store.communication(&m, Command::Refresh).unwrap().contacts[0]
            .unwrap()
            .name
            .as_str(),
        "Local"
    );
    assert_eq!(
        store.communication(
            &m,
            Command::Favorite {
                id: 1,
                favorite: true
            }
        ),
        Err(AppError::AccountRequired)
    );
    let command = Command::PrepareContact {
        id: ContactId::new(1).unwrap(),
        target: ComposeTarget::Message,
    };
    assert_eq!(
        store
            .communication(&m, command)
            .unwrap()
            .prepared
            .unwrap()
            .number
            .as_str(),
        "+123"
    );
    let after = store.read_private(&m, contacts, 0).unwrap();
    assert_eq!(
        &**after,
        &bytes[..n],
        "preparation never mutates a private record"
    );
    m.trusted_policy_mut().set_locked(true, 2).unwrap();
    assert_eq!(store.communication(&m, command), Err(AppError::Locked));
    assert_eq!(
        store.communication(&m, Command::Refresh),
        Err(AppError::Locked)
    );
    store.clear();
    m.trusted_policy_mut().set_locked(false, 3).unwrap();
    assert_eq!(store.communication(&m, command), Err(AppError::NotFound));
    assert!(
        store
            .communication(&m, Command::Refresh)
            .unwrap()
            .contacts
            .iter()
            .all(Option::is_none)
    );
}
