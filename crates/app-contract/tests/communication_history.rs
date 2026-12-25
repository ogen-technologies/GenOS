use gen_app_contract::{Text, communication::*};
#[test]
fn history_is_one_private_page_with_compact_public_routes() {
    let bytes = core::mem::size_of::<HistoryPage>();
    println!(
        "HistoryPage={bytes} B Route={} B",
        core::mem::size_of::<Route>()
    );
    assert!(bytes <= 6 * 1024);
    assert!(core::mem::size_of::<Route>() <= 16);
    let mut page = HistoryPage::empty(HistoryFilter::Messages);
    let entry = HistoryEntry {
        id: HistoryId {
            scope: [1; 32],
            value: 1,
        },
        kind: HistoryKind::OutgoingSms,
        state: HistoryState::Submitted,
        timestamp_kind: gen_app_contract::communication::TimestampKind::Unknown,
        at: 0,
        subscription: 1,
        number: Text::literal("1234"),
        text: Text::literal("Secret text"),
        partial: false,
        continuation: None,
    };
    assert!(!format!("{entry:?}").contains("Secret"));
    page.entries[0] = Some(entry);
    assert!(page.valid());
    page.entries[1] = page.entries[0].clone();
    assert!(!page.valid());
    page.entries[1] = None;
    page.entries[0].as_mut().unwrap().partial = true;
    assert!(!page.valid());
}

#[test]
fn cursor_encoding_is_canonical_and_optional_storage_is_compact() {
    let mut bytes = [7; 56];
    bytes[48..].fill(0);
    bytes[48] = 2;
    let cursor = HistoryCursor::from_service(bytes).unwrap();
    assert_eq!(cursor.as_bytes(), bytes);
    for invalid in [0, 6, 255] {
        bytes[48] = invalid;
        assert!(HistoryCursor::from_service(bytes).is_none());
    }
    bytes[48] = 4;
    assert!(HistoryCursor::from_service(bytes).is_some());
    bytes[48] = 1;
    bytes[55] = 1;
    assert!(HistoryCursor::from_service(bytes).is_none());
    assert!(core::mem::size_of::<Request>() <= 64);
}

#[test]
fn assembled_message_continuations_are_ordered_and_share_identity() {
    let anchor = HistoryId {
        scope: [2; 32],
        value: 7,
    };
    let mut page = HistoryPage::empty(HistoryFilter::Messages);
    page.conversation = Some(anchor);
    let first = HistoryEntry {
        id: anchor,
        kind: HistoryKind::IncomingSms,
        state: HistoryState::Received,
        at: 1,
        timestamp_kind: TimestampKind::Utc,
        subscription: 2,
        number: Text::literal("+1234"),
        text: Text::literal("first"),
        partial: false,
        continuation: Some(Continuation { part: 0, total: 3 }),
    };
    page.entries[0] = Some(first.clone());
    let mut second = first;
    second.text = Text::literal("second");
    second.continuation = Some(Continuation { part: 1, total: 3 });
    page.entries[1] = Some(second);
    assert!(page.valid());
    page.entries[1].as_mut().unwrap().continuation = Some(Continuation { part: 0, total: 3 });
    assert!(!page.valid());
    page.entries[1].as_mut().unwrap().continuation = Some(Continuation { part: 1, total: 4 });
    assert!(!page.valid());
    page.entries[1].as_mut().unwrap().continuation = Some(Continuation { part: 1, total: 3 });
    page.conversation = None;
    assert!(!page.valid());
    for part in 1..=8 {
        let mut bytes = [0; 56];
        bytes[48] = (part << 4) | 6;
        assert!(HistoryCursor::from_service(bytes).is_some());
    }
    let mut bytes = [0; 56];
    bytes[48] = 0x96;
    assert!(HistoryCursor::from_service(bytes).is_none());
}
