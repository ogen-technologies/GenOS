use gen_hal::status::{Date, utc_date};
#[test]
fn utc_conversion_is_bounded_and_handles_gregorian_leap_days() {
    assert_eq!(
        utc_date(0),
        Some(Date {
            year: 1970,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0
        })
    );
    assert_eq!(
        utc_date(951782400),
        Some(Date {
            year: 2000,
            month: 2,
            day: 29,
            hour: 0,
            minute: 0
        })
    );
    assert_eq!(
        utc_date(u32::MAX as u64),
        Some(Date {
            year: 2106,
            month: 2,
            day: 7,
            hour: 6,
            minute: 28
        })
    );
    assert_eq!(utc_date(u64::MAX), None);
}

#[test]
fn qualified_utc_requires_explicit_fresh_bounded_observation() {
    use gen_hal::status::{QualifiedUtc, UtcProvenance, UtcTracker};
    let p = UtcProvenance::AuthenticatedSynchronization;
    assert!(QualifiedUtc::new(50, 0, 10, 0, 1, p).is_none());
    assert!(QualifiedUtc::new(1_800_000_000, 0, 60_000_001, 0, 1, p).is_none());
    assert!(QualifiedUtc::new(1_800_000_000, 0, 60_000_000, 30_000_001, 1, p).is_none());
    assert!(QualifiedUtc::new(1_800_000_000, 0, 60_000_000, 0, 0, p).is_none());
    let sample = QualifiedUtc::new(1_800_000_000, 1_000_000, 61_000_000, 100_000, 1, p).unwrap();
    assert_eq!(sample.at(999_999), None);
    assert_eq!(sample.at(61_000_000), None);
    assert_eq!(sample.at(2_000_000), Some(1_800_000_001));
    let mut tracker = UtcTracker::new();
    assert_eq!(
        tracker.observe(Some(sample), 2_000_000),
        Some(1_800_000_001)
    );
    assert_eq!(tracker.observe(Some(sample), 1_999_999), None);
    assert_eq!(tracker.observe(None, 3_000_000), None);
    let rollback = QualifiedUtc::new(
        1_799_999_000,
        3_000_000,
        63_000_000,
        0,
        2,
        UtcProvenance::AttestedRtc,
    )
    .unwrap();
    assert_eq!(tracker.observe(Some(rollback), 3_000_000), None);
    assert_eq!(tracker.observe(Some(sample), 4_000_000), None);
    let renewed = QualifiedUtc::new(1_800_000_003, 4_000_000, 64_000_000, 100_000, 2, p).unwrap();
    assert_eq!(
        tracker.observe(Some(renewed), 4_000_000),
        Some(1_800_000_003)
    );
}
