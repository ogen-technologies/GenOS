use gen_telephony::{reassembly::*, sms::*, *};
fn part(reference: u16, part: u8, text: &str) -> DeliveredSms {
    DeliveredSms {
        origin: Text::new("+123").unwrap(),
        timestamp: Timestamp {
            year: 26,
            month: 11,
            day: 15,
            hour: 1,
            minute: 0,
            second: 0,
            offset_quarters: 0,
        },
        alphabet: Alphabet::Gsm7,
        concatenation: Some(Concatenation {
            reference,
            total: 2,
            part,
            wide: true,
        }),
        text: Text::new(text).unwrap(),
        class: None,
    }
}
#[test]
fn stable_sim_scopes_never_merge_reused_subscription_and_concat_reference() {
    let mut r = Reassembler::new(100).unwrap();
    let sub = SubscriptionId::from_raw(1).unwrap();
    assert_eq!(
        r.ingest_scoped([1; 32], sub, part(3, 1, "first"), 0)
            .unwrap(),
        Outcome::Pending
    );
    assert_eq!(
        r.ingest_scoped([2; 32], sub, part(3, 2, "second"), 1)
            .unwrap(),
        Outcome::Pending
    );
    let Outcome::Complete(message) = r
        .ingest_scoped([1; 32], sub, part(3, 2, " card"), 2)
        .unwrap()
    else {
        panic!("expected same-card completion");
    };
    assert_eq!(message.text.as_str(), "first card");
    assert_eq!(r.pending(), 1);
    r.clear();
    assert_eq!(r.pending(), 0);
}
#[test]
fn out_of_order_fragments_are_reassembled_without_duplicates() {
    let mut r = Reassembler::new(100).unwrap();
    let sub = SubscriptionId::from_raw(1).unwrap();
    assert_eq!(
        r.ingest(sub, part(3, 2, "world"), 0).unwrap(),
        Outcome::Pending
    );
    assert_eq!(
        r.ingest(sub, part(3, 2, "world"), 1).unwrap(),
        Outcome::Duplicate
    );
    assert_eq!(
        r.ingest(sub, part(3, 2, "different"), 2),
        Err(Error::Invalid)
    );
    let Outcome::Complete(m) = r.ingest(sub, part(3, 1, "hello "), 3).unwrap() else {
        panic!()
    };
    assert_eq!(m.text.as_str(), "hello world");
    assert_eq!(r.pending(), 0);
}
#[test]
fn subscription_and_sender_are_part_of_reassembly_identity() {
    let mut r = Reassembler::new(100).unwrap();
    let a = SubscriptionId::from_raw(1).unwrap();
    let b = SubscriptionId::from_raw(2).unwrap();
    r.ingest(a, part(3, 1, "a"), 0).unwrap();
    r.ingest(b, part(3, 2, "b"), 0).unwrap();
    assert_eq!(r.pending(), 2);
    let mut foreign = part(3, 2, "c");
    foreign.origin = Text::new("+456").unwrap();
    r.ingest(a, foreign, 0).unwrap();
    assert_eq!(r.pending(), 3);
}
#[test]
fn duplicates_do_not_extend_expiration_and_clock_rollback_erases_partial_text() {
    let mut r = Reassembler::new(10).unwrap();
    let s = SubscriptionId::from_raw(1).unwrap();
    r.ingest(s, part(1, 1, "secret"), 1).unwrap();
    r.ingest(s, part(1, 1, "secret"), 10).unwrap();
    assert_eq!(r.next_deadline(), Some(11));
    assert_eq!(r.expire(11).unwrap(), 1);
    r.ingest(s, part(1, 1, "secret"), 12).unwrap();
    assert_eq!(r.expire(11), Err(Error::Invalid));
    assert_eq!(r.pending(), 0);
}
#[test]
fn bounded_capacity_never_evicts_another_pending_message() {
    let mut r = Reassembler::new(100).unwrap();
    let s = SubscriptionId::from_raw(1).unwrap();
    for i in 0..MAX_ASSEMBLIES {
        r.ingest(s, part(i as u16, 1, "x"), 0).unwrap();
    }
    assert_eq!(r.ingest(s, part(50, 1, "x"), 0), Err(Error::Busy));
    assert_eq!(r.pending(), MAX_ASSEMBLIES);
    r.remove_subscription(s);
    assert_eq!(r.pending(), 0);
    assert!(core::mem::size_of::<Reassembler>() < 20 * 1024);
}
