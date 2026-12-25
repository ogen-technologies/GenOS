use ogen_t40_port::{
    interrupts::spi::Error,
    scanout::frame_irq::{self, Register, Registers, Series, Source, TARGET},
};

struct Bus {
    mask: u32,
    status: u32,
    writes: Vec<(Register, u32)>,
    calls: usize,
    fail_at: usize,
    fail_after_write: bool,
    ignored: bool,
}
impl Default for Bus {
    fn default() -> Self {
        Self {
            mask: 0x201e,
            status: 0x4003,
            writes: Vec::new(),
            calls: 0,
            fail_at: usize::MAX,
            fail_after_write: false,
            ignored: false,
        }
    }
}
impl Registers for Bus {
    fn read(&mut self, register: Register) -> Result<u32, Error> {
        self.calls += 1;
        if self.calls == self.fail_at {
            return Err(Error::Transport);
        }
        Ok(match register {
            Register::Enable => self.mask,
            Register::Status => self.status,
        })
    }
    fn write(&mut self, register: Register, value: u32) -> Result<(), Error> {
        self.calls += 1;
        if self.calls == self.fail_at && !self.fail_after_write {
            return Err(Error::Transport);
        }
        self.writes.push((register, value));
        if !self.ignored {
            match register {
                Register::Enable => self.mask = value,
                Register::Status => self.status &= value,
            }
        }
        if self.calls == self.fail_at {
            Err(Error::Transport)
        } else {
            Ok(())
        }
    }
}
fn exercise(source: &mut Source, bus: &mut Bus) -> Result<Series, Error> {
    source.suspend(bus)?;
    let mut series = Series::default();
    for i in 0..TARGET {
        source.arm(bus)?;
        bus.status = 3;
        let before = bus.calls;
        let raw = frame_irq::mask_and_acknowledge(bus)?;
        assert_eq!(bus.calls - before, 4);
        series.sample(raw, 1000 + 216_666 * u64::from(i))?;
    }
    source.mask_and_acknowledge(bus)?;
    source.restore(bus)?;
    Ok(series)
}
#[test]
fn complete_capture_restores_original_mask_without_changing_layers_or_reinjecting_status() {
    let mut bus = Bus::default();
    let mut source = Source::default();
    let series = exercise(&mut source, &mut bus).unwrap();
    assert_eq!(series.count, TARGET);
    assert_eq!(series.minimum, 216_666);
    assert_eq!(series.maximum, 216_666);
    assert_eq!(series.last - series.first, 216_666 * 15);
    assert_eq!(source.saved(), Some(0x201e));
    assert_eq!(source.initial_status(), 0x4003);
    assert_eq!(source.discarded_status(), 0);
    assert_eq!(bus.mask, 0x201e);
    assert_eq!(bus.status, 0);
    assert!(bus.writes.contains(&(Register::Status, !0x4003)));
    assert_eq!(source.suspend(&mut bus), Err(Error::Owned));
}
#[test]
fn every_partial_io_failure_preserves_restoration_intent() {
    let mut baseline = Bus::default();
    exercise(&mut Source::default(), &mut baseline).unwrap();
    for after in [false, true] {
        for failure in 1..=baseline.calls {
            let mut source = Source::default();
            let mut bus = Bus {
                fail_at: failure,
                fail_after_write: after,
                ..Bus::default()
            };
            assert_eq!(
                exercise(&mut source, &mut bus),
                Err(Error::Transport),
                "call {failure}"
            );
            bus.fail_at = usize::MAX;
            if source.saved().is_some() {
                source.mask_and_acknowledge(&mut bus).unwrap();
            }
            source.restore(&mut bus).unwrap();
            assert_eq!(bus.mask, 0x201e, "call {failure}");
        }
    }
}
#[test]
fn unexpected_frame_status_timing_capacity_and_underflow_are_not_success() {
    for status in [0, 1, 4, 6, u32::MAX] {
        let mut series = Series::default();
        assert_eq!(series.sample(status, 7), Err(Error::Readback));
        assert_eq!(series.count, 0);
        assert_eq!(series.raw_union, status);
    }
    let mut series = Series::default();
    series.sample(2, 100).unwrap();
    for tick in [99, 100] {
        assert_eq!(series.sample(2, tick), Err(Error::Readback));
    }
    assert_eq!(series.count, 1);
    for tick in 101..116 {
        series.sample(2, tick).unwrap();
    }
    assert_eq!(series.sample(2, 116), Err(Error::Readback));
    let mut bus = Bus::default();
    let mut source = Source::default();
    source.suspend(&mut bus).unwrap();
    bus.status = 6;
    assert_eq!(source.arm(&mut bus), Err(Error::Readback));
    assert_eq!(bus.mask, 0);
    assert_eq!(source.discarded_status(), 6);
    source.restore(&mut bus).unwrap();
}
#[test]
fn ignored_mask_changes_and_restore_are_detected_and_retryable() {
    let mut source = Source::default();
    let mut bus = Bus {
        ignored: true,
        ..Bus::default()
    };
    assert_eq!(source.suspend(&mut bus), Err(Error::Readback));
    bus.ignored = false;
    source.mask_and_acknowledge(&mut bus).unwrap();
    source.arm(&mut bus).unwrap();
    source.mask_and_acknowledge(&mut bus).unwrap();
    bus.ignored = true;
    assert_eq!(source.restore(&mut bus), Err(Error::Readback));
    bus.ignored = false;
    source.restore(&mut bus).unwrap();
    assert_eq!(bus.mask, 0x201e);
}
