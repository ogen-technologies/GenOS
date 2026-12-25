use gen_hal::power::{Drain, Preparation};
use gen_system::power::Action;
#[test]
fn waits_for_retirement_and_never_repeats_terminal_work() {
    for terminal in [Preparation::Ready, Preparation::Failed] {
        let mut d = Drain::default();
        let mut calls = 0;
        for at in 10..13 {
            assert_eq!(
                d.poll(Action::Restart, at, |a, t| {
                    assert_eq!(a, Action::Restart);
                    assert_eq!(t, at);
                    calls += 1;
                    Preparation::Pending
                }),
                Preparation::Pending
            );
        }
        assert_eq!(
            d.poll(Action::Restart, 14, |_, _| {
                calls += 1;
                terminal
            }),
            terminal
        );
        assert_eq!(
            d.poll(Action::Restart, 15, |_, _| panic!("terminal call")),
            terminal
        );
        assert_eq!(calls, 4);
    }
}
#[test]
fn delayed_frozen_and_reversed_clocks_fail_before_more_io() {
    for end in [9, 2_000_010] {
        let mut d = Drain::default();
        d.poll(Action::Shutdown, 10, |_, _| Preparation::Pending);
        assert_eq!(
            d.poll(Action::Shutdown, end, |_, _| panic!("expired owner")),
            Preparation::Failed
        );
    }
    let mut d = Drain::default();
    for _ in 0..4096 {
        assert_eq!(
            d.poll(Action::Shutdown, 10, |_, _| Preparation::Pending),
            Preparation::Pending
        );
    }
    assert_eq!(
        d.poll(Action::Shutdown, 10, |_, _| panic!("frozen counter")),
        Preparation::Failed
    );
}
