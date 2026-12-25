use gen_runtime::notifications::DeliverySchedule;

#[test]
fn repeated_failures_suspend_without_idle_polling_and_external_wake_resumes() {
    let mut schedule = DeliverySchedule::default();
    let mut now = 1;
    for delay in [1_000_000, 2_000_000, 4_000_000, 8_000_000, 16_000_000] {
        assert!(schedule.due(now));
        schedule.failed(now);
        assert!(!schedule.due(now));
        assert_eq!(schedule.delay(now), Some(delay));
        // A repeated UI refresh cannot remove backoff during an active attempt.
        schedule.wake();
        assert_eq!(schedule.delay(now), Some(delay));
        now += delay;
    }
    schedule.failed(now);
    assert_eq!(schedule.delay(u64::MAX), None);
    assert!(!schedule.due(u64::MAX));
    schedule.wake();
    assert!(schedule.due(now));
    schedule.completed();
    assert!(schedule.due(now));
    schedule.idle();
    assert_eq!(schedule.delay(now), None);
    schedule.wake();
    assert!(schedule.due(now));
}

#[test]
fn deadline_overflow_does_not_create_an_immediate_retry_loop() {
    let mut schedule = DeliverySchedule::default();
    schedule.failed(u64::MAX);
    assert_eq!(schedule.delay(u64::MAX), None);
    assert!(!schedule.due(u64::MAX));
}
