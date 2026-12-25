use gen_storage::{
    StoreError,
    page::{MAX_VALUE_BYTES, PAGE_BYTES, RecordKey, RecordPage, validate},
};
fn key(n: u8) -> RecordKey {
    RecordKey([n; 16])
}

#[test]
fn sorted_pages_update_remove_and_resume_without_positions_or_allocated_records() {
    let mut page = RecordPage::empty(7).unwrap();
    for n in [4, 1, 3, 2] {
        page.put(key(n), &[n; 30]).unwrap();
    }
    assert_eq!(
        page.iter().map(|(key, _)| key.0[0]).collect::<Vec<_>>(),
        vec![1, 2, 3, 4]
    );
    assert_eq!(
        page.after(key(2))
            .map(|(key, _)| key.0[0])
            .collect::<Vec<_>>(),
        vec![3, 4]
    );
    page.put(key(2), b"smaller").unwrap();
    page.put(key(3), &[8; 200]).unwrap();
    assert_eq!(page.get(key(2)), Some(&b"smaller"[..]));
    assert!(page.remove(key(1)));
    assert!(!page.remove(key(1)));
    assert_eq!(page.after(key(1)).next().unwrap().0, key(2));
    assert_eq!(validate(page.as_bytes()), Ok(()));
    let restored = RecordPage::decode(page.as_bytes()).unwrap();
    assert_eq!(restored.revision(), 7);
    assert_eq!(restored.len(), 3);
    assert_eq!(restored.get(key(3)), Some(&[8; 200][..]));
}

#[test]
fn capacity_errors_are_atomic_and_invalid_page_metadata_is_rejected() {
    let mut page = RecordPage::empty(1).unwrap();
    page.put(key(1), &[1; MAX_VALUE_BYTES]).unwrap();
    let before = page.as_bytes().to_vec();
    assert_eq!(
        page.put(key(2), &[2; MAX_VALUE_BYTES]),
        Err(StoreError::Capacity)
    );
    assert_eq!(page.as_bytes(), before);
    assert_eq!(
        page.put(key(1), &[3; MAX_VALUE_BYTES + 1]),
        Err(StoreError::Capacity)
    );
    assert_eq!(page.as_bytes(), before);
    for (offset, value) in [
        (0, 0),
        (16, 2),
        (18, 0),
        (19, 0),
        (20, 1),
        (PAGE_BYTES - 1, 1),
    ] {
        let mut bad = before.clone();
        bad[offset] = value;
        assert!(RecordPage::decode(&bad).is_err(), "offset {offset}");
    }
    assert!(RecordPage::empty(0).is_err());
}
