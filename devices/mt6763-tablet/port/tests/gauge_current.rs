use ogen_t40_port::pwrap::{
    self, Error, Registers,
    gauge::{self, Current, Sample},
};

struct Bus {
    reply: Option<u16>,
    control: u16,
    raw: u16,
    identity: u16,
    commands: Vec<(u16, u16)>,
    calls: usize,
    fail_at: usize,
    wait_set: bool,
    wait_clear: bool,
    changed: bool,
    wrong_final: bool,
}
impl Default for Bus {
    fn default() -> Self {
        Self {
            reply: None,
            control: 0x1200,
            raw: 0xedcb,
            identity: 0x5640,
            commands: Vec::new(),
            calls: 0,
            fail_at: usize::MAX,
            wait_set: false,
            wait_clear: false,
            changed: false,
            wrong_final: false,
        }
    }
}
impl Bus {
    fn access(&mut self) -> Result<(), Error> {
        self.calls += 1;
        if self.calls == self.fail_at {
            Err(Error::Transport)
        } else {
            Ok(())
        }
    }
}
impl Registers for Bus {
    fn read(&mut self, offset: u16) -> Result<u32, Error> {
        self.access()?;
        assert_eq!(offset, pwrap::STATUS);
        Ok(1 << 21 | self.reply.map_or(0, |v| 6 << 16 | u32::from(v)))
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error> {
        self.access()?;
        if offset == pwrap::CLEAR_VALID {
            assert_eq!(value, 1);
            self.reply = None;
            return Ok(());
        }
        assert_eq!(offset, pwrap::COMMAND);
        assert!(self.reply.is_none());
        let address = ((value >> 16 & 0x7fff) * 2) as u16;
        if value >> 31 == 0 {
            self.reply = Some(match address {
                8 => self.identity,
                gauge::OUTPUT => self.raw,
                gauge::CONTROL => {
                    let mut v = self.control;
                    if self.wait_set && v & 15 == 1 {
                        v &= !0x8000;
                    }
                    if self.changed && v & 15 == 1 {
                        v ^= 0x400;
                    }
                    if self.wrong_final && self.commands.last().is_some_and(|&(_, v)| v & 15 == 0) {
                        v ^= 0x200;
                    }
                    v
                }
                _ => panic!("unrelated PMIC read"),
            });
        } else {
            assert_eq!(address, gauge::CONTROL);
            let word = value as u16;
            assert!(matches!(word & 15, 0 | 1 | 8));
            assert_eq!(word & !0x800f, 0x1200);
            self.commands.push((address, word));
            self.control = word & !0x8000;
            if word & 15 == 1 || word & 15 == 8 && self.wait_clear {
                self.control |= 0x8000;
            }
        }
        Ok(())
    }
}
fn finish(owner: &mut Current, bus: &mut Bus, base: u64, increment: u64) -> Result<Sample, Error> {
    for i in 0..4200u64 {
        let before = bus.calls;
        let result = owner.poll(bus, base.wrapping_add(i * increment));
        assert!(
            bus.calls - before <= 2,
            "one status and command/ack per service poll"
        );
        match result {
            Ok(Some(sample)) => return Ok(sample),
            Err(e) => return Err(e),
            Ok(None) => {}
        }
    }
    panic!("unbounded gauge owner")
}
#[test]
fn current_is_latched_read_released_and_verified_without_charger_or_voltage_writes() {
    let mut owner = Current::new();
    let mut bus = Bus::default();
    let sample = finish(&mut owner, &mut bus, 0, 1300).unwrap();
    assert_eq!(
        sample,
        Sample {
            raw: 0xedcb,
            initial_control: 0x1200,
            final_control: 0x1200
        }
    );
    assert_eq!(
        bus.commands,
        [(0x508, 0x1201), (0x508, 0x9208), (0x508, 0x1200)]
    );
    let calls = bus.calls;
    for _ in 0..20 {
        assert_eq!(owner.poll(&mut bus, 0), Ok(Some(sample)));
    }
    assert_eq!(bus.calls, calls);
}
#[test]
fn every_bus_failure_is_terminal_and_the_owner_does_not_issue_cleanup_after_uncertainty() {
    let mut known = Bus::default();
    finish(&mut Current::new(), &mut known, 0, 1300).unwrap();
    for at in 1..=known.calls {
        let mut bus = Bus {
            fail_at: at,
            ..Bus::default()
        };
        let mut owner = Current::new();
        assert_eq!(finish(&mut owner, &mut bus, 0, 1300), Err(Error::Transport));
        let calls = bus.calls;
        for _ in 0..10 {
            assert_eq!(owner.poll(&mut bus, 999), Err(Error::Transport));
        }
        assert_eq!(calls, bus.calls);
    }
}
#[test]
fn absent_chip_busy_latch_and_changed_control_never_publish_a_measurement() {
    let mut wrong = Bus {
        identity: 0x5630,
        ..Bus::default()
    };
    assert_eq!(
        finish(&mut Current::new(), &mut wrong, 0, 1300),
        Err(Error::Identity)
    );
    assert!(wrong.commands.is_empty());
    for initial in [0x1201, 0x1208, 0x9200, u16::MAX] {
        let mut busy = Bus {
            control: initial,
            ..Bus::default()
        };
        assert_eq!(
            finish(&mut Current::new(), &mut busy, 0, 1300),
            Err(Error::Busy)
        );
        assert!(busy.commands.is_empty());
    }
    for (changed, wrong_final) in [(true, false), (false, true)] {
        let mut bus = Bus {
            changed,
            wrong_final,
            ..Bus::default()
        };
        assert_eq!(
            finish(&mut Current::new(), &mut bus, 0, 1300),
            Err(Error::Unavailable)
        );
    }
}
#[test]
fn ready_waits_and_frozen_or_reversed_counters_are_bounded_and_wrap_is_supported() {
    for (wait_set, wait_clear) in [(true, false), (false, true)] {
        let mut bus = Bus {
            wait_set,
            wait_clear,
            ..Bus::default()
        };
        assert_eq!(
            finish(&mut Current::new(), &mut bus, 0, 1300),
            Err(Error::Timeout)
        );
        let mut frozen = Bus {
            wait_set,
            wait_clear,
            ..Bus::default()
        };
        assert_eq!(
            finish(&mut Current::new(), &mut frozen, 0, 0),
            Err(Error::Timeout)
        );
    }
    let mut owner = Current::new();
    let mut bus = Bus::default();
    owner.poll(&mut bus, 100).unwrap();
    assert_eq!(owner.poll(&mut bus, 99), Err(Error::Invalid));
    assert!(
        finish(
            &mut Current::new(),
            &mut Bus::default(),
            u64::MAX - 4000,
            1300
        )
        .is_ok()
    );
}
#[test]
fn decoding_matches_original_cpu_oracle_and_ones_complement_zero_without_a_calibration_claim() {
    let fixture = include_str!("../../reference/gauge-current.hex");
    for line in fixture.lines() {
        let mut fields = line.split_ascii_whitespace();
        let raw = u16::from_str_radix(fields.next().unwrap(), 16).unwrap();
        let expected = fields.next().unwrap().parse::<i32>().unwrap();
        assert_eq!(
            Sample {
                raw,
                initial_control: 0,
                final_control: 0
            }
            .reference_microamps(),
            expected
        );
    }
    for raw in 0..=0x7fffu16 {
        let positive = Sample {
            raw,
            initial_control: 0,
            final_control: 0,
        }
        .reference_microamps();
        let negative = Sample {
            raw: !raw,
            initial_control: 0,
            final_control: 0,
        }
        .reference_microamps();
        assert_eq!(positive, -negative);
        assert!((0..=9_578_600).contains(&positive));
    }
}
