use gen_hal::execution::Clock;

#[test]
fn rendering_delays_do_not_consume_the_suspended_contexts_budget() {
    let clock = Clock::new();
    clock.resume(1000);
    let deadline = clock.ticks(1000) + 100;
    clock.suspend(1020);
    assert_eq!(clock.ticks(5000), 20);
    clock.resume(5000);
    clock.suspend(5030);
    clock.resume(9000);
    assert!(clock.ticks(9049) < deadline);
    assert!(
        clock.ticks(9050) >= deadline,
        "100 active ticks still exhaust the budget"
    );
}
#[test]
fn private_io_refunds_only_its_own_execution_and_never_refunds_ui_time_twice() {
    let clock = Clock::new();
    clock.resume(0);
    let mut deadline = 100;
    let io_start = clock.ticks(20);
    clock.suspend(30);
    clock.resume(1000);
    deadline += clock.ticks(1020) - io_start;
    assert_eq!(deadline, 130);
    assert!(clock.ticks(1099) < deadline);
    assert!(clock.ticks(1100) >= deadline);
}
#[test]
fn repeated_transitions_cannot_reset_or_wrap_the_consumed_allowance() {
    let clock = Clock::new();
    clock.resume(0);
    clock.resume(10);
    clock.suspend(20);
    clock.suspend(500);
    assert_eq!(clock.ticks(500), 20);
    clock.resume(0);
    clock.suspend(u64::MAX);
    assert_eq!(clock.ticks(u64::MAX), u64::MAX);
}
