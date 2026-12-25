use ogen_t40_port::gpu::{
    cache::{Access, Range, Sync},
    memory::{Error, Register, Registers},
    raster_image, scanout_image,
};
use std::collections::BTreeMap;

#[derive(Default)]
struct Bus {
    words: BTreeMap<u16, u32>,
    writes: Vec<(u16, u32)>,
    reads: usize,
    checks: usize,
    fail: Option<usize>,
    before: bool,
    fault: bool,
    ignore_clear: bool,
    ignore_clean: bool,
}
impl Registers for Bus {
    fn read(&mut self, reg: Register) -> Result<u32, Error> {
        self.reads += 1;
        Ok(*self.words.get(&reg.offset()).unwrap_or(&0))
    }
    fn write(&mut self, reg: Register, value: u32) -> Result<(), Error> {
        assert!(
            reg.permits_dma_write(value)
                || reg.permits_raster_write(value)
                || reg.permits_scanout_write(value)
        );
        self.writes.push((reg.offset(), value));
        let failed = self.fail == Some(self.writes.len());
        if failed && self.before {
            return Err(Error::Transport);
        }
        match reg.offset() {
            0x24 if !self.ignore_clear => *self.words.entry(0x20).or_default() &= !value,
            0x30 if !self.ignore_clean => *self.words.entry(0x20).or_default() |= 0x20000,
            _ => (),
        }
        if failed {
            Err(Error::Transport)
        } else {
            Ok(())
        }
    }
}
impl Access for Bus {
    fn check_faults(&mut self) -> Result<(), Error> {
        self.checks += 1;
        if self.fault {
            Err(Error::Fault)
        } else {
            Ok(())
        }
    }
}
fn step(op: &mut Sync, bus: &mut Bus, now: u64) -> Result<bool, Error> {
    let (reads, writes, checks) = (bus.reads, bus.writes.len(), bus.checks);
    let result = op.poll(bus, now);
    assert!(bus.reads - reads <= 1);
    assert!(bus.writes.len() - writes <= 3);
    assert!(bus.checks - checks <= 1);
    result
}

#[test]
fn drain_preserves_each_qualified_range_and_waits_without_looping() {
    for (range, lock) in [
        (Range::Commands, 0x10000d),
        (Range::Raster, raster_image::LOCK_ADDRESS),
        (Range::Scanout, scanout_image::LOCK_ADDRESS),
    ] {
        let mut op = Sync::drain(range, 0);
        let mut bus = Bus::default();
        bus.words.insert(0x2428, 1);
        for now in 1..10 {
            assert_eq!(step(&mut op, &mut bus, now), Ok(false));
        }
        assert!(bus.writes.is_empty());
        for phase in 0..3 {
            bus.words.insert(0x2428, 0);
            assert_eq!(step(&mut op, &mut bus, 10 + phase * 2), Ok(phase == 2));
            if phase < 2 {
                bus.words.insert(0x2428, 1);
                assert_eq!(step(&mut op, &mut bus, 11 + phase * 2), Ok(false));
                assert!(!op.complete());
            }
        }
        assert_eq!(
            bus.writes,
            [(0x2410, lock), (0x2414, 0), (0x2418, 2), (0x2418, 5)]
        );
        let before = (bus.reads, bus.writes.len(), bus.checks);
        assert_eq!(op.poll(&mut bus, u64::MAX), Ok(true));
        assert_eq!(before, (bus.reads, bus.writes.len(), bus.checks));
    }
    assert!(core::mem::size_of::<Sync>() <= 32);
}

#[test]
fn clean_requires_old_event_clear_new_event_and_final_acknowledgement() {
    let mut op = Sync::clean(0);
    let mut bus = Bus {
        ignore_clear: true,
        ignore_clean: true,
        ..Bus::default()
    };
    bus.words.insert(0x20, 0x20000);
    assert_eq!(step(&mut op, &mut bus, 1), Ok(false));
    assert_eq!(step(&mut op, &mut bus, 2), Ok(false));
    assert_eq!(bus.writes, [(0x24, 0x20000)]);
    bus.words.insert(0x20, 0);
    assert_eq!(step(&mut op, &mut bus, 3), Ok(false));
    assert_eq!(bus.writes.last(), Some(&(0x30, 8)));
    assert_eq!(step(&mut op, &mut bus, 4), Ok(false));
    bus.words.insert(0x20, 0x20000);
    assert_eq!(step(&mut op, &mut bus, 5), Ok(false));
    assert_eq!(step(&mut op, &mut bus, 6), Ok(false));
    bus.words.insert(0x20, 0);
    assert_eq!(step(&mut op, &mut bus, 7), Ok(true));
    assert_eq!(bus.writes, [(0x24, 0x20000), (0x30, 8), (0x24, 0x20000)]);
}

#[test]
fn lost_acknowledgement_at_every_write_is_terminal_even_if_applied() {
    for before in [true, false] {
        for drain in [true, false] {
            for fail in 1..=if drain { 4 } else { 3 } {
                let mut op = if drain {
                    Sync::drain(Range::Scanout, 0)
                } else {
                    Sync::clean(0)
                };
                let mut bus = Bus {
                    fail: Some(fail),
                    before,
                    ..Bus::default()
                };
                let mut error = None;
                for now in 1..10 {
                    match step(&mut op, &mut bus, now) {
                        Err(e) => {
                            error = Some(e);
                            break;
                        }
                        Ok(done) => assert!(!done),
                    }
                }
                assert_eq!(error, Some(Error::Transport));
                assert!(!op.complete());
                let unchanged = (bus.reads, bus.writes.len(), bus.checks);
                assert_eq!(op.poll(&mut bus, 100), Err(Error::Precondition));
                assert_eq!(unchanged, (bus.reads, bus.writes.len(), bus.checks));
            }
        }
    }
}

#[test]
fn total_deadline_and_reversed_time_fail_before_hardware_access() {
    for drain in [true, false] {
        for phase in 0..if drain { 3 } else { 4 } {
            for late in [9, 6_500_010, u64::MAX] {
                let mut op = if drain {
                    Sync::drain(Range::Commands, 10)
                } else {
                    Sync::clean(10)
                };
                let mut bus = Bus::default();
                for i in 0..phase {
                    assert_eq!(step(&mut op, &mut bus, 11 + i), Ok(false));
                }
                let unchanged = (bus.reads, bus.writes.len(), bus.checks);
                assert_eq!(
                    op.poll(&mut bus, late),
                    Err(if late == 9 {
                        Error::Clock
                    } else {
                        Error::Timeout
                    })
                );
                assert!(!op.complete());
                assert_eq!(unchanged, (bus.reads, bus.writes.len(), bus.checks));
            }
        }
    }
}

#[test]
fn owner_fault_policy_and_disappeared_bus_never_produce_a_fence() {
    for drain in [true, false] {
        for phase in 0..if drain { 3 } else { 4 } {
            let mut op = if drain {
                Sync::drain(Range::Raster, 0)
            } else {
                Sync::clean(0)
            };
            let mut bus = Bus::default();
            for now in 1..=phase {
                assert_eq!(step(&mut op, &mut bus, now), Ok(false));
            }
            bus.fault = true;
            let writes = bus.writes.len();
            assert_eq!(step(&mut op, &mut bus, 10), Err(Error::Fault));
            assert_eq!(writes, bus.writes.len());
            assert!(!op.complete());
        }
        let mut op = if drain {
            Sync::drain(Range::Commands, 0)
        } else {
            Sync::clean(0)
        };
        let mut bus = Bus::default();
        if !drain {
            assert_eq!(step(&mut op, &mut bus, 1), Ok(false));
        }
        bus.words
            .insert(if drain { 0x2428 } else { 0x20 }, u32::MAX);
        assert_eq!(step(&mut op, &mut bus, 2), Err(Error::Transport));
        assert!(!op.complete());
    }
}
