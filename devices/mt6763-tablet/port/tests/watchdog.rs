use ogen_t40_port::watchdog::{self, Error, Registers, Snapshot, Watchdog};

struct Model {
    mode: u32,
    length: u32,
    broken: bool,
    writes: Vec<(u16, u32)>,
}
impl Model {
    fn new(enabled: bool) -> Self {
        Self {
            mode: if enabled { 0x35 } else { 0x34 },
            length: 10 << 11 | 8,
            broken: false,
            writes: vec![],
        }
    }
}
impl Registers for Model {
    fn read(&mut self, offset: u16) -> Result<u32, Error> {
        if self.broken {
            return Err(Error::Transport);
        }
        match offset {
            watchdog::MODE => Ok(self.mode),
            watchdog::LENGTH => Ok(self.length),
            watchdog::STATUS => Ok(0x8000),
            _ => panic!("unexpected register read"),
        }
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error> {
        assert_eq!((offset, value), (watchdog::RESTART, watchdog::RELOAD_KEY));
        self.writes.push((offset, value));
        Ok(())
    }
}

#[test]
fn inherited_watchdog_is_reloaded_only_with_progress_and_unchanged_configuration() {
    let mut model = Model::new(true);
    let mut watchdog = Watchdog::start(&mut model, 100, 13_000_000).unwrap();
    assert_eq!(watchdog.feed_count(), 1);
    assert_eq!(watchdog.poll(&mut model, 130_099), Ok(false));
    assert_eq!(watchdog.poll(&mut model, 130_100), Ok(true));
    assert_eq!(watchdog.feed_count(), 2);
    assert_eq!(model.mode, 0x35);
    assert_eq!(model.length, 10 << 11 | 8);
    assert_eq!(model.writes.len(), 2);
}

#[test]
fn disabled_or_unavailable_watchdog_is_never_enabled_or_written() {
    let mut model = Model::new(false);
    assert!(!Snapshot::read(&mut model).unwrap().enabled());
    let mut watchdog = Watchdog::start(&mut model, 0, 13_000_000).unwrap();
    assert_eq!(watchdog.poll(&mut model, 13_000_000), Ok(false));
    assert!(model.writes.is_empty());
    for (mode, length) in [(u32::MAX, 8), (1, 8), (1, u32::MAX)] {
        model.mode = mode;
        model.length = length;
        assert!(Watchdog::start(&mut model, 0, 13_000_000).is_err());
    }
    assert!(model.writes.is_empty());
}

#[test]
fn configuration_change_or_failed_transport_latches_failure_without_feeding() {
    for change in 0..3 {
        let mut model = Model::new(true);
        let mut watchdog = Watchdog::start(&mut model, 0, 13_000_000).unwrap();
        match change {
            0 => model.mode ^= 4,
            1 => model.length ^= 32,
            _ => model.broken = true,
        }
        assert!(watchdog.poll(&mut model, 130_000).is_err());
        model.mode = 0x35;
        model.length = 10 << 11 | 8;
        model.broken = false;
        assert_eq!(
            watchdog.poll(&mut model, 260_000),
            Err(Error::ConfigurationChanged)
        );
        assert_eq!(model.writes.len(), 1);
    }
}

#[test]
fn counter_wrap_and_invalid_frequency_do_not_reconfigure_hardware() {
    let mut model = Model::new(true);
    assert!(Watchdog::start(&mut model, 0, 0).is_err());
    assert!(model.writes.is_empty());
    let mut watchdog = Watchdog::start(&mut model, u64::MAX - 100, 13_000_000).unwrap();
    assert_eq!(watchdog.poll(&mut model, 130_000), Ok(true));
}

#[test]
fn recovery_requires_reset_not_just_an_enabled_irq_and_a_bounded_inherited_timer() {
    for mode in 0..512 {
        let snapshot = Snapshot {
            mode,
            length: 10 << 11,
            status: 0,
        };
        let reset = mode & 1 != 0 && (mode & 8 == 0 || mode & 64 != 0);
        assert_eq!(snapshot.autonomous_reset(), reset);
        assert_eq!(snapshot.recovery_trial_timer(), reset && mode & 256 == 0);
    }
    for length in [0, 8, 11 << 11, 0xffe0] {
        assert!(
            !Snapshot {
                mode: 0x5d,
                length,
                status: 0
            }
            .recovery_trial_timer()
        );
    }
    assert!(
        Snapshot {
            mode: 0x5d,
            length: 0x5000,
            status: 0
        }
        .recovery_trial_timer()
    );
}
