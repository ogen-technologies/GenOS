use gen_app_contract::{
    AppError, Text,
    communication::{Command, ComposeTarget, ContactId, PreparedContact, Projection, Request},
    local_data::Record,
};

#[test]
fn contact_preparation_is_bounded_stable_and_rejects_missing_or_invalid_destinations() {
    assert!(core::mem::size_of::<Request>() <= 64);
    // The original contacts/draft owner keeps its 3 KiB budget. The explicit
    // eight-entry history page is a separate, bounded additive contract.
    assert!(
        core::mem::size_of::<Projection>()
            - core::mem::size_of::<Option<gen_app_contract::communication::HistoryPage>>()
            - core::mem::size_of::<Option<gen_app_contract::communication::MmsDetail>>()
            <= 3 * 1024
    );
    assert!(core::mem::size_of::<gen_app_contract::communication::HistoryPage>() <= 6 * 1024);
    assert!(core::mem::size_of::<gen_app_contract::communication::MmsDetail>() <= 3 * 1024);
    assert!(ContactId::new(0).is_none());
    let mut record = Record::empty();
    record.ids[2] = 17;
    record.contacts[2] = [Text::literal("Synthetic"), Text::literal("+33 (1) 23-45")];
    let id = ContactId::new(17).unwrap();
    let prepared = PreparedContact::from_record(&record, id, ComposeTarget::Phone).unwrap();
    assert_eq!(prepared.id, id);
    assert_eq!(prepared.number.as_str(), "+33 (1) 23-45");
    let mut projection = Projection::EMPTY;
    projection.prepared = Some(prepared);
    projection.clear();
    assert_eq!(projection.prepared, None);
    assert_eq!(
        PreparedContact::from_record(&record, ContactId::new(2).unwrap(), ComposeTarget::Message),
        Err(AppError::NotFound)
    );
    for number in ["", "+++", "é123", "123456789012345678901234567890123"] {
        record.contacts[2][1] = Text::new(number).unwrap();
        assert_eq!(
            PreparedContact::from_record(&record, id, ComposeTarget::Phone),
            Err(AppError::Invalid)
        );
    }
    record.contacts[2] = [Text::EMPTY; 2];
    assert_eq!(
        PreparedContact::from_record(&record, id, ComposeTarget::Phone),
        Err(AppError::NotFound)
    );
    assert_ne!(
        Command::Refresh,
        Command::PrepareContact {
            id,
            target: ComposeTarget::Phone
        }
    );
}
