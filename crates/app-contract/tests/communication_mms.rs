use gen_app_contract::{Text, communication::*};
fn detail() -> MmsDetail {
    let mut d = MmsDetail {
        id: HistoryId {
            scope: [1; 32],
            value: 9,
        },
        revision: 2,
        state: HistoryState::Received,
        subject: Text::literal("Private subject"),
        parts: [const { None }; PARTS],
        can_retrieve: false,
        network: Text::EMPTY,
        preview: None,
    };
    d.parts[0] = Some(MmsPart {
        index: 0,
        name: Text::literal("Private name"),
        media_type: Text::literal("text/plain"),
        bytes: 900,
        text_preview: true,
    });
    d
}
#[test]
fn multimedia_detail_has_separate_fixed_budget_and_redacted_debug() {
    println!(
        "MmsDetail={} bytes; request={} bytes; route={} bytes",
        core::mem::size_of::<MmsDetail>(),
        core::mem::size_of::<Request>(),
        core::mem::size_of::<Route>()
    );
    assert!(core::mem::size_of::<MmsDetail>() <= 3 * 1024);
    assert!(core::mem::size_of::<HistoryPage>() <= 6 * 1024);
    assert!(core::mem::size_of::<Request>() <= 64);
    assert!(core::mem::size_of::<Route>() <= 16);
    let mut d = detail();
    assert!(d.valid());
    assert!(!format!("{d:?}").contains("Private"));
    assert!(!format!("{:?}", d.parts[0]).contains("Private"));
    d.preview = Some(MmsPreview {
        part: 0,
        offset: 0,
        next: Some(512),
        text: Text::literal("Private body"),
        error: None,
    });
    assert!(d.valid());
    assert!(!format!("{:?}", d.preview).contains("Private"));
    d.preview.as_mut().unwrap().next = Some(901);
    assert!(!d.valid());
    d.preview = None;
    d.can_retrieve = true;
    d.network = Text::literal("Cellular");
    assert!(
        !d.valid(),
        "existing payload cannot advertise initial retrieval"
    );
    d.parts.fill(None);
    d.state = HistoryState::PendingDownload;
    assert!(d.valid());
    d.network.clear();
    assert!(!d.valid());
}
#[test]
fn metadata_cannot_select_a_missing_or_duplicate_part_and_clear_drops_private_detail() {
    let mut d = detail();
    d.parts[1] = d.parts[0].clone();
    assert!(!d.valid());
    d.parts[1] = None;
    d.preview = Some(MmsPreview {
        part: 4,
        offset: 0,
        next: None,
        text: Text::EMPTY,
        error: None,
    });
    assert!(!d.valid());
    d.preview = None;
    let mut p = Projection::EMPTY;
    p.mms = Some(d);
    p.clear();
    assert!(p.mms.is_none());
}
