use ogen_t40_port::eta6963::{
    Error, Operation,
    service::{Measurements, Reply, Request, Service, State},
};
const HZ: u64 = 13_000_000;
const RAW: [u8; 12] = [8, 11, 149, 130, 137, 135, 99, 76, 164, 0, 128, 60];

#[test]
fn cold_ownership_does_not_start_a_transaction_or_extend_its_deadline() {
    use ogen_t40_port::eta6963::Scope;
    let mut s = Service::in_scope(0, Scope::Resident);
    let started = 10 * HZ;
    assert_eq!(
        s.next(started),
        Ok(Some(Request::Charger(Operation::Read(11))))
    );
    assert_eq!(s.next(started + HZ / 2), Ok(None));
    assert_eq!(
        s.accept(Ok(Reply::Charger(Some(RAW[11]))), started + HZ),
        Err(Error::Deadline)
    );
    assert_eq!(s.next(started + HZ), Err(Error::Deadline));
    assert_eq!(s.next_deadline(), None);
    assert_eq!(s.samples(), 0);
}
fn reply(raw: &mut [u8; 12], request: Request, now: u64) -> Reply {
    match request {
        Request::Charger(Operation::Read(r)) => Reply::Charger(Some(raw[usize::from(r)])),
        Request::Charger(Operation::Write(c)) => {
            assert!(c.register() < 8);
            raw[usize::from(c.register())] =
                c.value() & if c.register() == 1 { !0x40 } else { 255 };
            Reply::Charger(None)
        }
        Request::Measure => Reply::Measurements(Measurements {
            observed_at: now,
            voltage_mv: 4130,
            thermistor_mv: 820,
            supply_mv: 2800,
            current_ua: -220_000,
        }),
    }
}
fn step(s: &mut Service, raw: &mut [u8; 12], now: &mut u64) -> Option<Request> {
    let action = s.next(*now).unwrap();
    if let Some(request) = action {
        assert_eq!(s.next(*now).unwrap(), None, "one outstanding request");
        s.accept(Ok(reply(raw, request, *now)), *now).unwrap();
    }
    if let Some(next) = s.next_deadline() {
        *now = next;
    }
    action
}
fn active(s: &mut Service, raw: &mut [u8; 12], now: &mut u64) {
    for _ in 0..200 {
        step(s, raw, now);
        if s.state() == State::Idle {
            return;
        }
    }
    panic!("unbounded entry");
}
fn closed(s: &mut Service, raw: &mut [u8; 12], now: &mut u64) {
    for _ in 0..100 {
        step(s, raw, now);
        if s.state() == State::Complete {
            assert_eq!(*raw, RAW);
            assert_eq!(s.next_deadline(), None);
            return;
        }
    }
    panic!("unbounded closure");
}
#[test]
fn continuous_monitoring_sleeps_between_samples_and_closes_after_feeding() {
    let mut raw = RAW;
    let mut now = 0;
    let mut s = Service::new(now);
    active(&mut s, &mut raw, &mut now);
    assert_eq!(raw[1], 27);
    // No work before the due instant, even if the UI keeps making frames.
    let due = s.next_deadline().unwrap();
    let before = s.latest().unwrap().observed_at + HZ / 2;
    for _ in 0..100 {
        assert_eq!(s.next(before), Ok(None));
    }
    assert_eq!(s.next_deadline(), Some(due));
    assert_eq!(s.samples(), 1);
    for _ in 0..2000 {
        step(&mut s, &mut raw, &mut now);
        if s.samples() >= 13 && s.state() == State::Idle {
            break;
        }
    }
    assert_eq!(s.samples(), 13);
    assert_eq!(s.feeds(), 1);
    assert_eq!(s.reason(), None);
    s.stop();
    closed(&mut s, &mut raw, &mut now);
}
#[test]
fn missing_sample_or_late_wakeup_disables_before_more_measurements() {
    for late in [false, true] {
        let mut raw = RAW;
        let mut now = 0;
        let mut s = Service::new(now);
        active(&mut s, &mut raw, &mut now);
        if late {
            now += 3 * HZ;
            assert_eq!(s.next(now), Ok(None));
        } else {
            assert_eq!(s.next(now), Ok(None));
            assert_eq!(s.next(now), Ok(Some(Request::Measure)));
            s.accept(Err(Error::Transport), now).unwrap();
        }
        let request = s.next(now).unwrap().unwrap();
        assert!(
            matches!(request, Request::Charger(Operation::Write(c)) if c.register()==1 && c.value()&0x10==0)
        );
        s.accept(Ok(reply(&mut raw, request, now)), now).unwrap();
        closed(&mut s, &mut raw, &mut now);
        assert_eq!(
            s.reason(),
            Some(if late { Error::Stale } else { Error::Transport })
        );
        assert!(
            s.terminal_failure(),
            "a completed drain cannot erase the failure"
        );
    }
}
#[test]
fn metrology_failure_is_visible_during_drain_before_the_terminal_state() {
    for resident in [false, true] {
        let mut raw = RAW;
        let mut now = 0;
        let mut s = if resident {
            Service::in_scope(now, ogen_t40_port::eta6963::Scope::Resident)
        } else {
            Service::new(now)
        };
        active(&mut s, &mut raw, &mut now);
        assert!(!s.terminal_failure());
        assert_eq!(s.next(now), Ok(None));
        assert_eq!(s.next(now), Ok(Some(Request::Measure)));
        s.accept(Err(Error::Transport), now).unwrap();
        assert_eq!(s.state(), State::Drive);
        assert!(
            s.terminal_failure(),
            "qualification must stop at the first fatal cause"
        );
        closed(&mut s, &mut raw, &mut now);
        assert!(s.terminal_failure());
    }
}
#[test]
fn stop_at_each_transition_drains_pending_work_without_reenable() {
    for stop_at in 0..130 {
        let mut raw = RAW;
        let mut now = 0;
        let mut s = Service::new(now);
        for tick in 0..400 {
            let request = s.next(now).unwrap();
            if tick == stop_at {
                s.stop();
            }
            if let Some(request) = request {
                s.accept(Ok(reply(&mut raw, request, now)), now).unwrap();
            }
            if s.state() == State::Complete {
                break;
            }
            now = s.next_deadline().unwrap();
        }
        assert_eq!(s.state(), State::Complete);
        assert_eq!(raw, RAW);
    }
}
#[test]
fn uncertain_i2c_never_retries_and_wrong_reply_never_escapes_failed_state() {
    for fail_at in 0..140 {
        let mut raw = RAW;
        let mut now = 0;
        let mut s = Service::new(now);
        let mut index = 0;
        for _ in 0..400 {
            if let Some(request) = s.next(now).unwrap() {
                if matches!(request, Request::Charger(_)) {
                    if index == fail_at {
                        assert_eq!(s.accept(Err(Error::Transport), now), Err(Error::Transport));
                        assert_eq!(s.state(), State::Failed);
                        assert_eq!(s.next(now), Err(Error::Transport));
                        assert_eq!(s.next_deadline(), None);
                        break;
                    }
                    index += 1;
                }
                s.accept(Ok(reply(&mut raw, request, now)), now).unwrap();
            }
            now = s.next_deadline().unwrap();
        }
        assert_eq!(s.state(), State::Failed);
    }
    let mut s = Service::new(0);
    s.next(0).unwrap();
    assert_eq!(s.accept(Ok(Reply::Charger(None)), 0), Err(Error::Protocol));
    assert_eq!(s.state(), State::Failed);
}
#[test]
fn reset_config_is_detected_and_cannot_feed_watchdog_defaults() {
    let mut raw = RAW;
    let mut now = 0;
    let mut s = Service::new(0);
    active(&mut s, &mut raw, &mut now);
    raw[4] = 0x89;
    for _ in 0..100 {
        step(&mut s, &mut raw, &mut now);
        if s.reason().is_some() {
            break;
        }
    }
    assert_eq!(s.reason(), Some(Error::Readback));
    assert_eq!(s.feeds(), 0);
    closed(&mut s, &mut raw, &mut now);
}
