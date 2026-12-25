use ogen_t40_port::eta6963::{Error, Operation, Owner, Phase, Sensors};
const HZ: u64 = 13_000_000;
const INITIAL: [u8; 12] = [
    8, 0x0b, 0x9e, 0x82, 0x89, 0x87, 0x63, 0x4c, 0xa4, 0x80, 0x80, 0x3c,
];
fn sensor(now: u64) -> Sensors {
    Sensors {
        observed_at: now,
        voltage_mv: 4231,
        thermistor_mv: 819,
        thermistor_supply_mv: 2801,
        current_ua: -1300,
        status: 0xa4,
        fault: 0,
        input_status: 0x80,
    }
}
fn reply(raw: &mut [u8; 12], op: Operation) -> Option<u8> {
    match op {
        Operation::Read(reg) => Some(raw[reg as usize]),
        Operation::Write(c) => {
            assert!(c.register() < 8);
            let mut value = c.value();
            if c.register() == 1 {
                value &= !0x40;
            } // Self-clearing watchdog pulse.
            raw[c.register() as usize] = value;
            None
        }
    }
}
fn drain(owner: &mut Owner, raw: &mut [u8; 12], now: u64) -> Vec<Operation> {
    let mut operations = Vec::new();
    for _ in 0..40 {
        let Some(op) = owner.next(now).unwrap() else {
            return operations;
        };
        assert_eq!(owner.next(now), Ok(None));
        operations.push(op);
        owner.accept(Ok(reply(raw, op)), now).unwrap();
    }
    panic!("Unbounded sequence")
}
#[test]
fn settings_are_read_back_disabled_before_enable_and_restored_disabled() {
    let mut raw = INITIAL;
    let mut o = Owner::new(raw, 0).unwrap();
    for _ in 0..16 {
        let op = o.next(0).unwrap().unwrap();
        let value = reply(&mut raw, op);
        assert_eq!(raw[1] & 0x10, 0);
        assert_eq!(o.enable(sensor(0), 0), Err(Error::Protocol));
        o.accept(Ok(value), 0).unwrap();
    }
    assert_eq!(o.phase(), Phase::Ready);
    assert_eq!(&raw[..8], &[4, 0x0b, 0x84, 0, 0x58, 0x99, 0x66, 0x0c]);
    o.enable(sensor(0), 0).unwrap();
    assert_eq!(drain(&mut o, &mut raw, 0).len(), 2);
    assert_eq!(o.phase(), Phase::Active);
    assert_eq!(raw[1], 0x1b);
    o.stop(1).unwrap();
    let operations = drain(&mut o, &mut raw, 1);
    assert_eq!(operations.len(), 18);
    assert!(matches!(operations[0],Operation::Write(c)if c.register()==1&&c.value()==0x0b));
    assert_eq!(raw, INITIAL);
    assert_eq!(o.phase(), Phase::Complete);
    assert_eq!(o.next(2), Ok(None));
    assert_eq!(o.next_deadline(), None);
}
#[test]
fn unknown_identity_live_charge_faults_and_otg_are_not_adopted() {
    for index in [0, 1, 5, 7, 8, 9, 10, 11] {
        let mut raw = INITIAL;
        raw[index] = 0xff;
        assert!(Owner::new(raw, 0).is_err());
    }
    for control in [0x1b, 0x2b, 0x4b] {
        let mut raw = INITIAL;
        raw[1] = control;
        assert!(Owner::new(raw, 0).is_err());
    }
    for identity in 0..=255 {
        let mut raw = INITIAL;
        raw[11] = identity;
        assert_eq!(Owner::new(raw, 0).is_ok(), identity == 0x3c);
    }
}
#[test]
fn every_uncertain_configuration_exchange_is_terminal_and_never_enables() {
    for fail_at in 0..16 {
        for failure in [Error::Transport, Error::Readback] {
            let mut raw = INITIAL;
            let mut o = Owner::new(raw, 0).unwrap();
            for index in 0..=fail_at {
                let op = o.next(0).unwrap().unwrap();
                if index == fail_at {
                    assert_eq!(o.accept(Err(failure), 0), Err(failure));
                } else {
                    o.accept(Ok(reply(&mut raw, op)), 0).unwrap();
                }
            }
            assert_eq!(raw[1] & 0x10, 0);
            assert_eq!(o.next(0), Err(failure));
            assert_eq!(o.phase(), Phase::Failed);
            assert_eq!(o.enable(sensor(0), 0), Err(failure));
        }
    }
    let mut raw = INITIAL;
    let mut o = Owner::new(raw, 0).unwrap();
    let op = o.next(0).unwrap().unwrap();
    o.accept(Ok(reply(&mut raw, op)), 0).unwrap();
    o.next(0).unwrap().unwrap();
    assert_eq!(o.accept(Ok(Some(0x1b)), 0), Err(Error::Readback));
}
#[test]
fn stale_missing_or_out_of_model_sensors_cannot_enable() {
    let good = sensor(0);
    let cases = [
        Sensors {
            observed_at: 1,
            ..good
        },
        Sensors {
            voltage_mv: 0,
            ..good
        },
        Sensors {
            voltage_mv: 4251,
            ..good
        },
        Sensors {
            thermistor_mv: 0,
            ..good
        },
        Sensors {
            thermistor_supply_mv: 1,
            ..good
        },
        Sensors {
            current_ua: i32::MIN,
            ..good
        },
        Sensors {
            fault: 0x80,
            ..good
        },
        Sensors {
            status: 0xa6,
            ..good
        },
        Sensors {
            input_status: 0x84,
            ..good
        },
    ];
    for sample in cases {
        let mut raw = INITIAL;
        let mut o = Owner::new(raw, 0).unwrap();
        drain(&mut o, &mut raw, 0);
        assert!(o.enable(sample, 0).is_err());
        assert_eq!(o.phase(), Phase::Ready);
        assert_eq!(o.next(0), Ok(None));
        assert_eq!(raw[1] & 0x10, 0);
    }
    assert!(good.validate(2 * HZ + 1, false).is_err());
    assert!(good.validate(2 * HZ, false).is_ok());
    // Full battery and zero measured current are normal, not false failures.
    assert!(
        Sensors {
            current_ua: 0,
            status: 0xbc,
            ..good
        }
        .validate(0, false)
        .is_ok()
    );
}
#[test]
fn watchdog_feed_requires_fresh_healthy_readings_and_does_not_reset_safety_timer() {
    let mut raw = INITIAL;
    let mut o = Owner::new(raw, 0).unwrap();
    drain(&mut o, &mut raw, 0);
    o.enable(sensor(0), 0).unwrap();
    drain(&mut o, &mut raw, 0);
    for second in 1..=10 {
        o.monitor(sensor(second * HZ), second * HZ).unwrap();
    }
    let ops = drain(&mut o, &mut raw, 10 * HZ);
    assert_eq!(ops.len(), 2);
    assert!(matches!(ops[0],Operation::Write(c)if c.register()==1&&c.value()==0x5b));
    assert_eq!(raw[5], 0x99);
    assert_eq!(o.phase(), Phase::Active);
    let late = sensor(40 * HZ);
    assert_eq!(o.monitor(late, 40 * HZ), Err(Error::Stale));
    assert_eq!(o.phase(), Phase::Disable);
}
#[test]
fn stopped_or_expired_monitor_returns_to_disabled_preimages() {
    for failure in [false, true] {
        let mut raw = INITIAL;
        let mut o = Owner::new(raw, 0).unwrap();
        drain(&mut o, &mut raw, 0);
        o.enable(sensor(0), 0).unwrap();
        drain(&mut o, &mut raw, 0);
        if failure {
            assert_eq!(
                o.monitor(
                    Sensors {
                        fault: 8,
                        ..sensor(1)
                    },
                    1
                ),
                Err(Error::Supply)
            );
        }
        let now = if failure { 1 } else { 2 * HZ + 1 };
        assert_eq!(drain(&mut o, &mut raw, now).len(), 18);
        assert_eq!(raw, INITIAL);
    }
}
#[test]
fn backwards_time_protocol_errors_and_operation_deadlines_fail_closed() {
    let mut o = Owner::new(INITIAL, 100).unwrap();
    assert_eq!(o.next(99), Err(Error::Time));
    let mut o = Owner::new(INITIAL, 0).unwrap();
    assert_eq!(o.next(HZ), Err(Error::Deadline));
    let mut o = Owner::new(INITIAL, 0).unwrap();
    assert_eq!(o.accept(Ok(None), 0), Err(Error::Protocol));
    let mut raw = INITIAL;
    let mut o = Owner::new(raw, u64::MAX - 2).unwrap();
    drain(&mut o, &mut raw, 0);
    assert_eq!(o.phase(), Phase::Ready);
}
