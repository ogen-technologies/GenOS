use gen_desktop::{
    Desktop,
    data::Field,
    preferences::MAX_BYTES,
    widgets::{
        Board, Plan, Tags, VERSION, Widget,
        tags::{self, Error},
    },
};

#[test]
fn words_are_bounded_atomic_utf8_deduplicated_and_strictly_decoded() {
    let mut tags = Tags::EMPTY;
    tags.add("#Sécurité").unwrap();
    tags.add("pro").unwrap();
    assert!(tags.contains("SECURITE"));
    for word in ["securite", "SÉCURITÉ"] {
        let before = tags;
        assert_eq!(tags.add(word), Err(Error::Duplicate));
        assert_eq!(tags, before);
    }
    for word in [
        "",
        "deux mots",
        "<code>",
        "a/b",
        "ab\u{202e}cd",
        "beaucoup_trop_long_pour_un_tag",
    ] {
        let before = tags;
        assert!(tags.add(word).is_err());
        assert_eq!(tags, before);
    }
    assert_eq!(Tags::decode(tags.encoded()), Ok(tags));
    for bytes in [
        &b"tag"[..],
        &b"tag\0\0"[..],
        &b"Tag\0tag\0"[..],
        &b"deux mots\0"[..],
        &b"\xff\0"[..],
        &b" tag \0"[..],
    ] {
        assert!(Tags::decode(bytes).is_err());
    }
    assert!(!tags.remove(7));
    assert!(tags.remove(0));
    assert_eq!(tags.iter().collect::<Vec<_>>(), ["pro"]);
    for word in ["a", "b", "c"] {
        tags.add(word).unwrap();
    }
    assert_eq!(tags.add("d"), Err(Error::Capacity));
    let mut packed = Tags::EMPTY;
    packed.add("abcdefghijklmnopqrstuvwx").unwrap();
    packed.add("abcdef").unwrap();
    assert_eq!(packed.encoded().len(), 32);
    assert_eq!(Tags::decode(packed.encoded()), Ok(packed));
    assert_eq!(packed.add("z"), Err(Error::Capacity));
    assert_eq!(core::mem::size_of::<Tags>(), 32);
}
fn tagged(a: &[&str]) -> Tags {
    let mut out = Tags::EMPTY;
    for word in a {
        out.add(word).unwrap();
    }
    out
}
#[test]
fn filters_combine_completed_tags_and_offer_unique_prefix_completions() {
    let mut board = Board::new();
    let mut plan = board.plan();
    plan.items[0].as_mut().unwrap().tags = tagged(&["Santé", "pro"]);
    plan.items[1].as_mut().unwrap().tags = tagged(&["santé", "perso"]);
    plan.items[2].as_mut().unwrap().tags = tagged(&["temps", "pro"]);
    board.apply(plan).unwrap();
    let w = board.items()[0].unwrap();
    for query in ["", "san", "SANTE pro", "#santé #pr", "sante pro "] {
        assert!(w.tags.matches(query), "{query}");
    }
    for query in ["perso", "san pro ", "pro santee"] {
        assert!(!w.tags.matches(query), "{query}");
    }
    let words = |query| {
        tags::complete(board.items(), query, None)
            .into_iter()
            .flatten()
            .map(|r| {
                board.items()[usize::from(r.widget)]
                    .unwrap()
                    .tags
                    .word(usize::from(r.word))
                    .unwrap()
                    .to_owned()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(words("sa"), ["Santé"]);
    assert_eq!(words("sante p"), ["pro", "perso"]);
    assert_eq!(words("sante pro "), [] as [&str; 0]);
    let choices = tags::complete_at(board.items(), "sa pro", 2, None);
    assert_eq!(choices[0], Some(tags::Reference { widget: 0, word: 0 }));
    let token = tags::token_at("santé pro", 6);
    assert_eq!((token.start, token.end, token.cursor), (0, 6, 6));
    assert_eq!(
        tags::token_at("santé", 5).cursor,
        6,
        "invalid UTF8 offset falls back safely"
    );
    let selected = tagged(&["SANTE"]);
    let choices = tags::complete(board.items(), "", Some(&selected));
    assert!(choices.iter().flatten().all(|r| {
        !tags::equal(
            board.items()[usize::from(r.widget)]
                .unwrap()
                .tags
                .word(usize::from(r.word))
                .unwrap(),
            "sante",
        )
    }));
}

#[test]
fn authentic_v8_geometry_and_settings_migrate_with_empty_tags() {
    let d = Desktop::new();
    let mut bytes = [0; MAX_BYTES];
    let n = d.encode_preferences(&mut bytes, false, false);
    let start = 15 + u16::from_le_bytes([bytes[13], bytes[14]]) as usize;
    let mut legacy = bytes[..start].to_vec();
    legacy[4] = 8;
    let mut at = start;
    for _ in 0..gen_desktop::widgets::CAPACITY {
        let present = bytes[at];
        at += 1;
        legacy.push(present);
        if present != 0 {
            assert_ne!(bytes[at], 255);
            legacy.extend_from_slice(&bytes[at..at + 7]);
            at += 7;
            assert_eq!(bytes[at], 0);
            at += 1;
        }
    }
    let tail = n - gen_desktop::appearance::Visual::ENCODED_BYTES;
    assert_eq!(at, tail - 2 - gen_desktop::controls::GRID_CAPACITY / 2);
    // v8 used a full byte per destination and had no colour extension.
    for &packed in &bytes[at..tail - 2] {
        for value in [packed & 15, packed >> 4] {
            legacy.push(if value == 15 || value == 12 {
                255
            } else {
                value
            });
        }
    }
    legacy.extend_from_slice(&bytes[tail - 2..tail]);
    let loaded = Desktop::decode_preferences(&legacy).unwrap().0;
    assert_eq!(loaded.widgets().plan(), d.widgets().plan());
    assert_eq!(loaded.controls(), d.controls());
}
#[test]
fn preference_payload_round_trips_tags_and_legacy_plans_have_no_revision_churn() {
    let mut d = Desktop::new();
    let mut w = d.widgets().items()[0].unwrap();
    w.tags = tagged(&["système", "perso"]);
    d.update_widget(0, Some(w)).unwrap();
    let mut bytes = [0; MAX_BYTES];
    let n = d.encode_preferences(&mut bytes, false, false);
    assert_eq!(&bytes[..5], b"OGDP\x0c");
    let loaded = Desktop::decode_preferences(&bytes[..n]).unwrap().0;
    assert_eq!(loaded.widgets().plan(), d.widgets().plan());
    let mut old = Desktop::new();
    let mut v2 = old.widgets().plan();
    v2.version = 2;
    let revision = old.revision();
    old.apply_widget_plan(v2).unwrap();
    assert_eq!(old.revision(), revision);
    let mut p = Plan {
        version: VERSION,
        items: core::array::from_fn(|i| {
            Some(Widget::new(Field::Uptime, (i % 4 + i / 4 * 8) as u8))
        }),
    };
    for w in p.items.iter_mut().flatten() {
        w.tags = tagged(&["abcdefghijklmnopqrstuvwx", "abcdef"]);
    }
    d.apply_widget_plan(p).unwrap();
    let n = d.encode_preferences(&mut bytes, false, false);
    assert!(n <= MAX_BYTES);
    assert_eq!(
        Desktop::decode_preferences(&bytes[..n])
            .unwrap()
            .0
            .widgets()
            .plan(),
        d.widgets().plan()
    );
}
