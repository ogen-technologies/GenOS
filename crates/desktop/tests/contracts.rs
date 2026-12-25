use gen_desktop::{
    Desktop,
    account::{Account, CloudError, Profile},
    catalog::{AppId, Control},
    data::{Broker, DataError, Field, Text, Value},
    search::{self, Query, ServiceSearchProvider},
    widgets::{Board, PlanError, Presentation},
};
use gen_policy::App;

fn envelope() -> Vec<u8> {
    let mut b = b"GDS1\x03\x00\x00\x00\x3c\x00\x00\x00".to_vec();
    b.extend_from_slice(b"private note");
    b
}
#[test]
fn publications_require_field_consent_and_kernel_publisher_identity() {
    let mut broker = Broker::new();
    let bytes = envelope();
    assert_eq!(
        broker.publish_wire(App::Notes, &bytes, 10),
        Err(DataError::NotShared)
    );
    broker.grant(Field::NotePreview, true);
    assert_eq!(
        broker.publish_wire(App::Atlas, &bytes, 10),
        Err(DataError::WrongPublisher)
    );
    broker.publish_wire(App::Notes, &bytes, 10).unwrap();
    assert_eq!(
        broker.read(Field::NotePreview, 10, true),
        Err(DataError::Locked)
    );
    assert_eq!(
        broker.read(Field::NotePreview, 9, false),
        Err(DataError::Invalid)
    );
    assert_eq!(
        broker.read(Field::NoteCount, 10, false),
        Err(DataError::NotShared)
    );
    assert_eq!(
        broker.read(Field::NotePreview, 69, false),
        Ok(Value::Text(Text::new("private note").unwrap()))
    );
    assert_eq!(
        broker.read(Field::NotePreview, 70, false),
        Err(DataError::Expired)
    );
    broker.grant(Field::NotePreview, false);
    broker.grant(Field::NotePreview, true);
    assert_eq!(
        broker.read(Field::NotePreview, 11, false),
        Err(DataError::Missing)
    );
}
#[test]
fn untrusted_envelopes_cannot_change_schema_or_smuggle_code_controls() {
    let mut broker = Broker::new();
    broker.grant(Field::NotePreview, true);
    for len in 0..12 {
        assert!(
            broker
                .publish_wire(App::Notes, &envelope()[..len], 0)
                .is_err()
        );
    }
    for (offset, value) in [(0, b'X'), (4, 255), (6, 255), (7, 1)] {
        let mut b = envelope();
        b[offset] = value;
        assert!(broker.publish_wire(App::Notes, &b, 0).is_err());
    }
    let mut b = envelope();
    b[8..12].copy_from_slice(&3601u32.to_le_bytes());
    assert_eq!(
        broker.publish_wire(App::Notes, &b, 0),
        Err(DataError::Invalid)
    );
    b = envelope();
    b.push(0);
    assert_eq!(
        broker.publish_wire(App::Notes, &b, 0),
        Err(DataError::Invalid)
    );
    assert!(Text::new("\u{202e}hidden").is_err());
    assert!(Text::new(&"a".repeat(81)).is_err());
    assert!(
        broker
            .publish(App::Notes, Field::NotePreview, Value::Number(3), 0, 60)
            .is_err()
    );
    assert!(
        broker
            .publish(
                App::Notes,
                Field::NotePreview,
                Value::Text(Text::EMPTY),
                u64::MAX,
                60
            )
            .is_err()
    );
}
#[test]
fn widget_plans_are_bounded_atomic_and_do_not_authorize_data() {
    let mut board = Board::new();
    let before = board.plan().items;
    let mut plan = board.plan();
    plan.version = gen_desktop::widgets::VERSION + 1;
    assert_eq!(board.apply(plan), Err(PlanError::Version));
    plan = board.plan();
    plan.items[0].as_mut().unwrap().cell = 1;
    assert_eq!(board.apply(plan), Err(PlanError::Overlap));
    assert_eq!(*board.items(), before);
    plan = board.plan();
    plan.items[0].as_mut().unwrap().cell = 255;
    assert_eq!(board.apply(plan), Err(PlanError::Geometry));
    let index = board.add(Field::NotePreview).unwrap();
    let broker = Broker::new();
    assert_eq!(
        broker.read(Field::NotePreview, 0, false),
        Err(DataError::NotShared)
    );
    let mut w = board.items()[index].unwrap();
    w.presentation = Presentation::Gauge;
    assert_eq!(board.update(index, Some(w)), Err(PlanError::Binding));
    board.move_to(0, 3).unwrap();
    assert_eq!(board.items()[0].unwrap().cell, 2);
    // The destination stays pinned; a collision moves forward from its old
    // cell, instead of swapping with the source's now-vacant footprint.
    assert_eq!(board.items()[1].unwrap().cell, 4);
    for _ in 0..8 {
        board.add(Field::Uptime).unwrap();
    }
    assert_eq!(board.add(Field::Uptime), Err(PlanError::Full));
}
#[test]
fn shortcut_swaps_and_favorites_preserve_unique_bounded_slots() {
    let mut desktop = Desktop::new();
    assert!(!desktop.pin(Control::Bluetooth, 5));
    desktop.pin(Control::Wifi, 4);
    assert_eq!(desktop.shortcuts()[0], Some(Control::Settings));
    desktop.pin(Control::Bluetooth, 4);
    assert_eq!(desktop.pool(0), Some(Control::Wifi));
    desktop.unpin(Control::Bluetooth);
    assert_eq!(desktop.shortcuts()[4], None);
    for app in [AppId::Phone, AppId::Messages, AppId::Contacts] {
        assert!(desktop.toggle_favorite(app));
    }
    assert!(!desktop.toggle_favorite(AppId::Atlas));
    assert!(desktop.toggle_favorite(AppId::Notes));
    assert!(desktop.toggle_favorite(AppId::Atlas));
    for (i, a) in desktop.favorites().iter().enumerate() {
        assert!(a.is_none() || !desktop.favorites()[..i].contains(a));
    }
}
struct Provider(usize);
impl ServiceSearchProvider for Provider {
    fn submit(&mut self, _: &search::Request) -> Result<(), CloudError> {
        self.0 += 1;
        Ok(())
    }
}
#[test]
fn cloud_requires_profile_authentication_and_explicit_query_consent() {
    let mut account = Account::new();
    let mut provider = Provider(0);
    let mut session = search::Session::new();
    session.edit(|query| {
        query.insert('a');
    });
    let id = session.begin().unwrap();
    let request = session.request(id).unwrap();
    assert_eq!(
        search::submit(&account, true, &request, &mut provider),
        Err(CloudError::LocalOnly)
    );
    assert_eq!(account.authenticated(), Err(CloudError::LocalOnly));
    account.set_profile(Profile::CloudOptional);
    assert_eq!(
        search::submit(&account, true, &request, &mut provider),
        Err(CloudError::NotConnected)
    );
    account.authenticated().unwrap();
    assert_eq!(
        search::submit(&account, false, &request, &mut provider),
        Err(CloudError::ConsentRequired)
    );
    assert_eq!(provider.0, 0);
    search::submit(&account, true, &request, &mut provider).unwrap();
    assert_eq!(provider.0, 1);
    account.set_profile(Profile::LocalOnly);
    assert!(!account.connected());
}
#[test]
fn local_search_handles_accents_utf8_capacity_and_deletion() {
    let mut q = Query::new();
    for c in "PARAMETRES".chars() {
        q.push(c);
    }
    assert_eq!(search::result(&q, 0), Some(AppId::Settings));
    q.clear();
    for _ in 0..32 {
        assert!(q.push('é'));
    }
    assert!(!q.push('x'));
    q.pop();
    assert!(q.push('x'));
    assert!(!q.push('\n'));
    q.clear();
    assert_eq!(q.as_str(), "");
}

#[test]
fn each_installed_subject_owns_a_separate_publication_namespace() {
    let mut broker = Broker::new();
    for (app, field) in [
        (App::Notes, Field::NotePreview),
        (App::Atlas, Field::AtlasStatus),
        (App::Capture, Field::CaptureStatus),
    ] {
        let value = Value::Text(Text::new("local value").unwrap());
        assert_eq!(
            broker.publish(app, field, value, 0, 60),
            Err(DataError::NotShared)
        );
        broker.grant(field, true);
        broker.publish(app, field, value, 0, 60).unwrap();
        for other in App::ALL {
            if other != app {
                assert_eq!(
                    broker.publish(other, field, value, 1, 60),
                    Err(DataError::WrongPublisher)
                );
            }
        }
    }
}

#[test]
fn desktop_revisions_track_valid_mutations_and_rejected_plans_are_atomic() {
    let mut d = Desktop::new();
    let initial = d.revision();
    d.set_brightness(255);
    d.pin(Control::Wifi, 0);
    d.unpin(Control::Bluetooth);
    d.set_profile(Profile::LocalOnly);
    assert_eq!(
        d.revision(),
        initial,
        "no-op changes must not invalidate consumers"
    );
    let before = d.widgets().plan();
    let mut invalid = before;
    invalid.items[0].as_mut().unwrap().cell = 1;
    assert_eq!(d.apply_widget_plan(invalid), Err(PlanError::Overlap));
    assert_eq!(d.widgets().plan(), before);
    assert_eq!(d.revision(), initial);
    d.set_brightness(0);
    assert_eq!(d.brightness(), 35);
    assert_eq!(d.revision(), initial + 1);
    d.add_widget(Field::NotePreview).unwrap();
    assert_eq!(d.revision(), initial + 2);
    assert_eq!(d.widgets().items().iter().flatten().count(), 4);
}
