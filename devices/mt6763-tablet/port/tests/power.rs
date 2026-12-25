use ogen_t40_port::pwrap::{self, Counter, Error, PowerError, PowerOff, Registers};
struct Clock(u64);
impl Counter for Clock {
    fn now(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(1000);
        self.0
    }
}
struct Bus {
    chip: u16,
    charger: bool,
    busy: bool,
    hold: u16,
    valid: bool,
    response: u16,
    writes: Vec<(u32, u16)>,
    fail: Option<u32>,
}
impl Default for Bus {
    fn default() -> Self {
        Self {
            chip: 0x5640,
            charger: false,
            busy: false,
            hold: 0xa543,
            valid: false,
            response: 0,
            writes: vec![],
            fail: None,
        }
    }
}
impl Registers for Bus {
    fn read(&mut self, offset: u16) -> Result<u32, Error> {
        assert_eq!(offset, pwrap::STATUS);
        Ok(1 << 21
            | if self.valid {
                6 << 16 | u32::from(self.response)
            } else {
                0
            })
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error> {
        if offset == pwrap::CLEAR_VALID {
            assert_eq!(value, 1);
            self.valid = false;
            return Ok(());
        }
        assert_eq!(offset, pwrap::COMMAND);
        let addr = ((value >> 16) & 0x7fff) << 1;
        if value >> 31 == 0 {
            self.valid = true;
            self.response = match addr {
                8 => self.chip,
                0x3c8 => u16::from(self.charger) << 4,
                0xa08 => u16::from(self.busy) << 6,
                0x346 => self.hold,
                _ => panic!("foreign PMIC read {addr:x}"),
            };
        } else {
            self.writes.push((addr, value as u16));
            if self.fail == Some(addr) {
                return Err(Error::Transport);
            }
            match addr {
                0xa08 => assert_eq!(value as u16, 0x4301),
                0xa42 => assert_eq!(value as u16, 1),
                0x346 => {
                    assert_eq!(value as u16, self.hold & !1);
                    self.hold = value as u16;
                }
                _ => panic!("foreign PMIC write {addr:x}"),
            }
        }
        Ok(())
    }
}
#[test]
fn power_off_only_commits_the_exact_rtc_recipe_then_clears_the_supply_hold_bit() {
    let mut bus = Bus::default();
    let mut off = PowerOff::default();
    off.request(&mut bus, &mut Clock(0), 13_000_000).unwrap();
    assert_eq!(bus.writes, [(0xa08, 0x4301), (0xa42, 1), (0x346, 0xa542)]);
    assert!(off.attempted());
    let before = bus.writes.len();
    assert_eq!(
        off.request(&mut bus, &mut Clock(0), 13_000_000),
        Err(PowerError::Source(Error::Failed))
    );
    assert_eq!(bus.writes.len(), before);
}
#[test]
fn charger_and_foreign_chip_or_busy_rtc_cannot_start_a_supply_write() {
    for case in 0..3 {
        let mut bus = Bus::default();
        match case {
            0 => bus.charger = true,
            1 => bus.chip = 0x5630,
            _ => bus.busy = true,
        }
        let mut off = PowerOff::default();
        assert!(off.request(&mut bus, &mut Clock(0), 13_000_000).is_err());
        assert!(!off.attempted());
        assert!(bus.writes.is_empty());
        if case == 0 {
            bus.charger = false;
            off.request(&mut bus, &mut Clock(0), 13_000_000).unwrap();
        }
    }
}
#[test]
fn uncertain_trigger_failure_is_latched_and_never_retried_or_followed_by_power_hold() {
    let mut bus = Bus {
        fail: Some(0xa42),
        ..Bus::default()
    };
    let mut off = PowerOff::default();
    assert!(off.request(&mut bus, &mut Clock(0), 13_000_000).is_err());
    assert!(off.attempted());
    assert_eq!(bus.writes, [(0xa08, 0x4301), (0xa42, 1)]);
    bus.fail = None;
    assert!(off.request(&mut bus, &mut Clock(0), 13_000_000).is_err());
    assert_eq!(bus.writes.len(), 2);
}
