use gen_desktop::data::{DataError, Field, Text, Value};
use gen_shell::Shell;

#[test]
fn enabling_one_field_does_not_refresh_another_fields_expired_publication() {
    let mut s = Shell::new();
    let mut out = String::new();
    for command in [
        "unlock",
        "app notes",
        "select files-write",
        "allow always 600",
        "note secret",
    ] {
        s.execute(command, 1, &mut out).unwrap();
    }
    s.widget_share(Field::NotePreview, true, 2).unwrap();
    assert_eq!(
        s.widget_value(Field::NotePreview, 3602),
        Err(DataError::Expired)
    );
    s.widget_share(Field::NoteCount, true, 3602).unwrap();
    assert_eq!(s.widget_value(Field::NoteCount, 3602), Ok(Value::Number(1)));
    assert_eq!(
        s.widget_value(Field::NotePreview, 3602),
        Err(DataError::Expired)
    );
}

#[test]
fn publication_cannot_rewind_the_supervisors_clock() {
    use gen_policy::App;
    let mut s = Shell::new();
    let mut out = String::new();
    s.execute("unlock", 10, &mut out).unwrap();
    s.widget_share(Field::NotePreview, true, 10).unwrap();
    let wire = b"GDS1\x03\x00\x00\x00\x3c\x00\x00\x00secret";
    s.publish_widget(App::Notes, wire, 10).unwrap();
    s.execute("foreground notes", 20, &mut out).unwrap();
    assert!(s.widget_value(Field::NotePreview, 15).is_err());
    assert!(s.publish_widget(App::Notes, wire, 15).is_err());
    assert!(s.policy().faulted());
    assert!(s.widget_value(Field::NotePreview, 30).is_err());
}
#[test]
fn explicit_field_publication_lock_revoke_and_emergency_are_enforced() {
    let mut s = Shell::new();
    let mut out = String::new();
    for command in [
        "unlock",
        "app notes",
        "select files-write",
        "allow always 600",
        "note secret",
    ] {
        s.execute(command, 1, &mut out).unwrap();
    }
    assert_eq!(
        s.widget_value(Field::NotePreview, 1),
        Err(DataError::NotShared)
    );
    s.widget_share(Field::NotePreview, true, 2).unwrap();
    assert_eq!(
        s.widget_value(Field::NotePreview, 2),
        Ok(Value::Text(Text::new("secret").unwrap()))
    );
    assert_eq!(
        s.widget_value(Field::NoteCount, 2),
        Err(DataError::NotShared)
    );
    s.execute("lock", 3, &mut out).unwrap();
    assert_eq!(
        s.widget_value(Field::NotePreview, 3),
        Err(DataError::Locked)
    );
    s.execute("unlock", 4, &mut out).unwrap();
    s.widget_share(Field::NotePreview, false, 4).unwrap();
    assert_eq!(
        s.widget_value(Field::NotePreview, 4),
        Err(DataError::NotShared)
    );
    s.widget_share(Field::NotePreview, true, 5).unwrap();
    s.execute("panic", 6, &mut out).unwrap();
    assert!(!s.widget_shared(Field::NotePreview));
    s.execute("unlock", 7, &mut out).unwrap();
    assert_eq!(
        s.widget_value(Field::NotePreview, 7),
        Err(DataError::NotShared)
    );
}
