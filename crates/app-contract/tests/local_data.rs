use gen_app_contract::{
    AppError, Text,
    local_data::{BYTES, Record},
};

#[test]
fn borrowed_decode_erases_old_and_partial_private_records_and_preserves_the_wire() {
    let mut source = Record::empty();
    source.contacts[0] = [Text::literal("New contact"), Text::literal("+123")];
    let mut bytes = [0; BYTES];
    let n = source.encode(4, &mut bytes).unwrap();
    let mut target = Record::empty();
    for end in 0..n {
        target.draft = [Text::literal("Old secret"), Text::literal("+999")];
        target.contacts[7] = [Text::literal("Old contact"), Text::literal("+998")];
        assert!(target.decode_into(4, &bytes[..end]).is_err());
        assert!(target.draft.iter().all(Text::is_empty));
        assert!(target.contacts.iter().flatten().all(Text::is_empty));
        assert_eq!(target.selected, None);
        assert_eq!(target.mode, 0);
        assert_eq!(target.ids, [0; 8]);
        assert_eq!(target.intent, None);
    }
    target.decode_into(4, &bytes[..n]).unwrap();
    assert_eq!(target.contacts, source.contacts);
    let mut encoded = [0; BYTES];
    let written = target.encode(4, &mut encoded).unwrap();
    assert_eq!(&encoded[..written], &bytes[..n]);
}
#[test]
fn legacy_contacts_migrate_without_losing_text_selection_or_reusing_ids() {
    let mut record = Record::empty();
    record.contacts[0] = [Text::literal("Éloïse"), Text::literal("+33 1 23")];
    record.contacts[3] = [Text::literal("Sam"), Text::literal("012345")];
    record.selected = Some(3);
    let mut bytes = [0; BYTES];
    let n = record.encode(4, &mut bytes).unwrap();
    bytes[4] = 2;
    let mut migrated = Record::decode(4, &bytes[..n - 73]).unwrap();
    assert_eq!(migrated.selected, Some(3));
    assert_eq!(migrated.contacts, record.contacts);
    assert_eq!(migrated.ids, [1, 0, 0, 2, 0, 0, 0, 0]);
    migrated.favorites = 8;
    let n = migrated.encode(4, &mut bytes).unwrap();
    let mut loaded = Record::decode(4, &bytes[..n]).unwrap();
    assert_eq!(loaded.ids, migrated.ids);
    assert_eq!(loaded.favorites, 8);
    loaded.contacts[0] = [Text::EMPTY; 2];
    loaded.encode(4, &mut bytes).unwrap();
    loaded.contacts[0] = [Text::literal("New"), Text::literal("+1")];
    loaded.encode(4, &mut bytes).unwrap();
    assert_eq!(loaded.ids[0], 3);
    assert_eq!(loaded.ids[3], 2);
    let n = loaded.encode(4, &mut bytes).unwrap();
    bytes[4] = 1;
    let mut v1 = bytes[..n - 73].to_vec();
    v1.remove(7);
    assert!(Record::decode(4, &v1).is_ok());
}
#[test]
fn full_record_is_bounded_and_malformed_ids_numbers_and_truncations_fail_closed() {
    use gen_app_contract::communication::{HistoryPage, MmsDetail, Projection};
    let projection = std::hint::black_box(core::mem::size_of::<Projection>());
    let history = core::mem::size_of::<Option<HistoryPage>>();
    let mms = core::mem::size_of::<Option<MmsDetail>>();
    let base = projection.checked_sub(history + mms).unwrap();
    println!(
        "Communication projection={projection} B = base {base} B + history {history} B + MMS {mms} B"
    );
    // Preserve the original contacts/drafts budget, including their alignment.
    // Extensions count their Option storage too, and the combined owner has a
    // ceiling equal to the sum of the three independently checked contracts.
    assert!(base <= 3 * 1024);
    assert!(history <= 6 * 1024);
    assert!(mms <= 3 * 1024);
    assert!(projection <= (3 + 6 + 3) * 1024);
    assert!(
        std::hint::black_box(core::mem::size_of::<gen_app_contract::communication::Request>())
            <= 64
    );
    let mut r = Record::empty();
    for c in &mut r.contacts {
        *c = [
            Text::new(&"é".repeat(48)).unwrap(),
            Text::literal("01234567890123456789012345678901"),
        ];
    }
    r.draft = [Text::literal("Draft"), Text::literal("+123")];
    let mut b = [0; BYTES];
    let n = r.encode(4, &mut b).unwrap();
    assert!(n <= BYTES);
    assert!(Record::decode(4, &b[..n]).is_ok());
    for end in 0..n {
        assert!(Record::decode(4, &b[..end]).is_err(), "truncation {end}");
    }
    b[n - 8..n].copy_from_slice(&1u64.to_le_bytes());
    assert!(matches!(Record::decode(4, &b[..n]), Err(AppError::Invalid)));
    r.contacts[0][1] = Text::literal("é");
    let n = r.encode(4, &mut b).unwrap();
    assert!(Record::decode(4, &b[..n]).is_err());
}

#[test]
fn action_identity_roundtrips_and_legacy_drafts_migrate_without_a_token() {
    for kind in [3, 5] {
        let mut record = Record::empty();
        record.draft = [Text::literal("+12345"), Text::literal("Draft retained")];
        if kind == 3 {
            record.draft = [Text::EMPTY, Text::literal("+12345")];
        }
        record.intent =
            Some(gen_app_contract::telephony_request::IntentId::from_bytes([9; 16]).unwrap());
        let mut bytes = [0; BYTES];
        let n = record.encode(kind, &mut bytes).unwrap();
        assert_eq!(bytes[4], 4);
        let loaded = Record::decode(kind, &bytes[..n]).unwrap();
        assert_eq!(loaded.intent, record.intent);
        assert_eq!(loaded.draft, record.draft);
        bytes[4] = 2;
        let legacy = Record::decode(kind, &bytes[..n - 16]).unwrap();
        assert_eq!(legacy.intent, None);
        assert_eq!(legacy.draft, record.draft);
        assert!(Record::decode(kind, &bytes[..n]).is_err());
    }
}
