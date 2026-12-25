use gen_hal::display::Power;
use ogen_t40_port::backlight::{Backlight, COMMIT, CONTROL, ENABLE, Error, Registers};
struct Bus {
    en: u32,
    control: u32,
    commit: u32,
    writes: Vec<(u16, u32)>,
}
impl Bus {
    fn new() -> Self {
        Self {
            en: 0x81,
            control: 0xa00003ff | 432 << 16,
            commit: 0,
            writes: Vec::new(),
        }
    }
}
impl Registers for Bus {
    fn read(&mut self, at: u16) -> Result<u32, Error> {
        Ok(match at {
            ENABLE => self.en,
            CONTROL => self.control,
            COMMIT => self.commit,
            _ => panic!(),
        })
    }
    fn write(&mut self, at: u16, value: u32) -> Result<(), Error> {
        self.writes.push((at, value));
        match at {
            ENABLE => self.en = value,
            CONTROL => self.control = value,
            COMMIT => self.commit = value,
            _ => panic!(),
        };
        Ok(())
    }
}
#[test]
fn sleep_disables_output_and_wake_restores_user_level_with_all_other_fields_preserved() {
    let mut r = Bus::new();
    let mut b = Backlight::capture(&mut r).unwrap();
    let on = Power {
        on: true,
        brightness: 65,
    };
    let off = Power { on: false, ..on };
    b.apply(&mut r, on).unwrap();
    let level = r.control;
    b.apply(&mut r, off).unwrap();
    assert_eq!(r.en, 0x80);
    assert_eq!(r.control, 0xa00103ff);
    b.apply(&mut r, on).unwrap();
    assert_eq!(r.en, 0x81);
    assert_eq!(r.control, level);
    let n = r.writes.len();
    b.apply(&mut r, on).unwrap();
    assert_eq!(r.writes.len(), n);
    for writes in r.writes.chunks_exact(4) {
        assert_eq!(&writes[2..], [(COMMIT, 1), (COMMIT, 0)]);
    }
}
#[test]
fn unknown_period_or_busy_commit_never_writes_a_register() {
    let mut r = Bus::new();
    r.control ^= 1;
    assert!(Backlight::capture(&mut r).is_err());
    assert!(r.writes.is_empty());
    let mut r = Bus::new();
    r.commit = 1;
    assert!(Backlight::capture(&mut r).is_err());
    assert!(r.writes.is_empty());
}
