use gen_system::power::charging::{Decision, Session};

#[test]
fn telemetry_and_hold_do_not_open_the_old_session() {
    let mut s = Session::new(100);
    assert_eq!(s.poll(100, None, true), Decision::Wait);
    assert_eq!(s.poll(2_999_999, Some(true), false), Decision::Wait);
    assert_eq!(s.poll(3_000_000, Some(true), true), Decision::Restart);
    assert_eq!(s.poll(3_000_001, Some(false), false), Decision::Restart);
}
#[test]
fn disconnect_must_remain_observed_and_stable() {
    let mut s = Session::new(0);
    for (now, power) in [
        (0, Some(false)),
        (400_000, None),
        (500_000, Some(false)),
        (900_000, Some(true)),
        (1_000_000, Some(false)),
    ] {
        assert_eq!(s.poll(now, power, false), Decision::Wait);
    }
    assert_eq!(s.poll(1_499_999, Some(false), true), Decision::Wait);
    assert_eq!(s.poll(1_500_000, Some(false), true), Decision::Shutdown);
    assert_eq!(s.poll(1_500_001, Some(true), true), Decision::Shutdown);
}
#[test]
fn unknown_or_reversed_time_is_terminal() {
    let mut s = Session::new(100);
    assert_eq!(s.poll(3_000_099, None, false), Decision::Wait);
    assert_eq!(s.poll(3_000_100, None, false), Decision::Fault);
    assert_eq!(s.poll(3_000_101, Some(true), true), Decision::Fault);
    assert_eq!(
        Session::new(100).poll(99, Some(true), true),
        Decision::Fault
    );
    let mut s = Session::new(0);
    assert_eq!(s.poll(10_000_000, Some(true), false), Decision::Wait);
    assert_eq!(s.poll(13_000_000, None, false), Decision::Fault);
}
