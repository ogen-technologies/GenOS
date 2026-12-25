use ogen_t40_port::{eta6963::Sensors, runtime_trial::Observation};

fn sample(at: u64, current: i32) -> Sensors {
    Sensors {
        observed_at: at,
        voltage_mv: 4100,
        current_ua: current,
        thermistor_mv: 820,
        thermistor_supply_mv: 2800,
        status: 0x34,
        fault: 0,
        input_status: 0x80,
    }
}
#[test]
fn repeated_projections_do_not_invent_samples_or_hide_negative_current() {
    let mut o = Observation::default();
    o.sample(0, sample(1, -200_000));
    o.sample(0, sample(1, 500_000));
    o.sample(0, sample(2, -100_000));
    o.sample(1, sample(3, 180_000));
    o.sample(3, sample(4, 190_000));
    assert!(!o.failed);
    assert_eq!(o.windows[0].count, 2);
    assert_eq!(o.windows[0].current, [-200_000, -100_000]);
    assert_eq!(o.windows[0].current_sum, -300_000);
    assert_eq!(o.windows[1].current_sum, 180_000);
    assert_eq!(o.windows[2].count, 0);
    assert_eq!(o.windows[3].current_sum, 190_000);
}
#[test]
fn invalid_time_phase_sensor_and_exhaustion_are_sticky() {
    for mode in 0..4 {
        let mut o = Observation::default();
        o.sample(0, sample(2, 0));
        match mode {
            0 => o.sample(0, sample(1, 0)),
            1 => o.sample(4, sample(3, 0)),
            2 => {
                let mut s = sample(3, 0);
                s.thermistor_supply_mv = 0;
                o.sample(0, s);
            }
            _ => {
                for at in 3..=66 {
                    o.sample(0, sample(at, 0));
                }
            }
        }
        assert!(o.failed);
        let count = o.windows[0].count;
        o.sample(0, sample(100, 0));
        assert_eq!(o.windows[0].count, count);
    }
}

#[test]
fn extended_observation_retains_every_sample_and_the_worst_gap_in_fixed_memory() {
    let mut o = Observation::extended();
    for at in 1..=180 {
        o.sample(0, sample(at * 13_000_000, -200_000));
    }
    assert!(!o.failed);
    assert_eq!(o.windows[0].count, 180);
    assert_eq!(o.windows[0].current_sum, -36_000_000);
    o.sample(1, sample(184 * 13_000_000, 180_000));
    assert_eq!(o.max_gap, 4 * 13_000_000);
    for at in 185..=440 {
        o.sample(1, sample(at * 13_000_000, 180_000));
    }
    assert!(o.failed);
    assert_eq!(o.windows[1].count, 256);
    assert!(core::mem::size_of::<Observation>() <= 256);
}

#[test]
fn charger_window_preserves_transient_faults_and_mixed_charge_states() {
    let mut o = Observation::default();
    let mut s = sample(1, 0);
    s.status = 0x3c;
    o.sample(0, s);
    // Repeated projections cannot replace the state of a fresh observation.
    s.fault = 1;
    o.sample(0, s);
    assert_eq!(o.windows[0].fault_or, 0);
    s.observed_at = 2;
    s.status = 0x34;
    s.input_status = 0;
    o.sample(0, s);
    let w = &o.windows[0];
    assert_eq!(w.status_and, 0x34);
    assert_eq!(w.status_or, 0x3c);
    assert_eq!(w.fault_or, 1);
    assert!(!w.input_valid);
    assert_eq!(w.count, 2);
    assert_eq!(o.windows[1].count, 0);
}
