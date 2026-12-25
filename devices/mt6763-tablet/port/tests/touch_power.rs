use ogen_t40_port::pwrap::{self, Counter, Error, Registers, TouchRail};

struct Clock(u64);
impl Counter for Clock {
    fn now(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(1000);
        self.0
    }
}
struct Pmic {
    chip: u16,
    voltage: u16,
    enable: u16,
    state: u32,
    writes: Vec<(u16, u16)>,
    never_stable: bool,
    fail_committed_write: bool,
}
impl Default for Pmic {
    fn default() -> Self {
        Self {
            chip: 0x5640,
            voltage: 0x900,
            enable: 0,
            state: 1 << 21,
            writes: Vec::new(),
            never_stable: false,
            fail_committed_write: false,
        }
    }
}
impl Registers for Pmic {
    fn read(&mut self, offset: u16) -> Result<u32, Error> {
        assert_eq!(offset, pwrap::STATUS);
        Ok(self.state)
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error> {
        if offset == pwrap::CLEAR_VALID {
            assert_eq!(value, 1);
            self.state = 1 << 21;
            return Ok(());
        }
        assert_eq!(offset, pwrap::COMMAND);
        let address = (((value >> 16) & 0x7fff) << 1) as u16;
        if value & (1 << 31) != 0 {
            assert_eq!(
                address, 0x1060,
                "only the established shared rail may be written"
            );
            self.enable = value as u16;
            self.writes.push((address, value as u16));
            self.state = 1 << 21;
            if core::mem::take(&mut self.fail_committed_write) {
                return Err(Error::Transport);
            }
        } else {
            let value = match address {
                8 => self.chip,
                0x1060 => self.enable,
                0x126e => self.voltage,
                0x1070 => {
                    if self.enable & 1 != 0 && !self.never_stable {
                        0x8000
                    } else {
                        0x200
                    }
                }
                _ => panic!("unexpected PMIC read"),
            };
            self.state = (1 << 21) | (6 << 16) | u32::from(value);
        }
        Ok(())
    }
}

#[test]
fn activation_preserves_every_other_bit_and_restore_releases_only_this_lease() {
    let mut pmic = Pmic {
        enable: 0xa0,
        ..Pmic::default()
    };
    let mut rail = TouchRail::new();
    let mut clock = Clock(0);
    rail.enable(&mut pmic, &mut clock, 13_000_000).unwrap();
    assert!(rail.changed());
    assert_eq!(pmic.enable, 0xa1);
    rail.restore(&mut pmic, &mut clock, 13_000_000).unwrap();
    assert!(!rail.changed());
    assert_eq!(pmic.enable, 0xa0);
    assert_eq!(pmic.voltage, 0x900);
    assert_eq!(pmic.writes, [(0x1060, 0xa1), (0x1060, 0xa0)]);
}

#[test]
fn an_already_enabled_shared_rail_is_never_disabled() {
    let mut pmic = Pmic {
        enable: 1,
        ..Pmic::default()
    };
    let mut rail = TouchRail::new();
    let mut clock = Clock(0);
    rail.enable(&mut pmic, &mut clock, 13_000_000).unwrap();
    assert!(!rail.changed());
    rail.restore(&mut pmic, &mut clock, 13_000_000).unwrap();
    assert!(pmic.writes.is_empty());
    assert_eq!(pmic.enable, 1);
}

#[test]
fn wrong_chip_or_voltage_never_authorizes_a_write() {
    for (chip, voltage) in [(0x5630, 0x900), (0x5640, 0xb00), (0x5640, 0)] {
        let mut pmic = Pmic {
            chip,
            voltage,
            ..Pmic::default()
        };
        let mut rail = TouchRail::new();
        assert_eq!(
            rail.enable(&mut pmic, &mut Clock(0), 13_000_000),
            Err(Error::Identity)
        );
        assert!(pmic.writes.is_empty());
        assert!(!rail.changed());
    }
}

#[test]
fn uncertain_write_and_stabilization_timeout_keep_the_restoration_intent() {
    for committed in [true, false] {
        let mut pmic = Pmic {
            fail_committed_write: committed,
            never_stable: !committed,
            ..Pmic::default()
        };
        let mut rail = TouchRail::new();
        let mut clock = Clock(u64::MAX - 1000);
        assert!(rail.enable(&mut pmic, &mut clock, 13_000_000).is_err());
        assert!(rail.changed());
        assert_eq!(pmic.enable, 1);
        rail.restore(&mut pmic, &mut clock, 13_000_000).unwrap();
        assert_eq!(pmic.enable, 0);
        assert!(!rail.changed());
    }
}
