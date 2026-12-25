use ogen_t40_port::pwrap::{self, Counter, Error, Registers, telemetry};
use std::collections::BTreeMap;
struct Clock(u64);
impl Counter for Clock {
    fn now(&mut self) -> u64 {
        self.0 += 100;
        self.0
    }
}
struct Bus {
    values: BTreeMap<u32, u16>,
    valid: bool,
    response: u16,
    writes: Vec<(u32, u16)>,
    fail: Option<u32>,
    stuck: bool,
}
impl Default for Bus {
    fn default() -> Self {
        Self {
            values: BTreeMap::from([
                (8, 0x5640),
                (0xa08, 0x4301),
                (0xa12, 17),
                (0xa14, 54),
                (0xa16, 12),
                (0xa18, 8),
                (0xa1c, 11),
                (0xa1e, 58),
                (0x7ec, 0x20),
                (0x7b8, 0x8000 | 25000),
            ]),
            valid: false,
            response: 0,
            writes: Vec::new(),
            fail: None,
            stuck: false,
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
        let address = ((value >> 16) & 0x7fff) << 1;
        if self.fail == Some(address) {
            return Err(Error::Transport);
        }
        if value >> 31 == 0 {
            self.response = *self.values.get(&address).expect("typed PMIC read");
            if address == 0xa08 && !self.stuck && self.writes.iter().any(|&(a, _)| a == 0xa42) {
                self.response &= !0x40;
            }
            self.valid = true;
        } else {
            self.writes.push((address, value as u16));
            match address {
                0xa08 => assert_eq!(value as u16, self.values[&0xa08] | 0x4320),
                0xa42 => assert_eq!(value as u16, 1),
                0x7ec => assert_eq!(value as u16, 0x21),
                _ => panic!("unqualified PMIC write"),
            }
        }
        Ok(())
    }
}
fn read_rtc(b: &mut Bus, c: &mut Clock, hz: u64) -> Result<u64, Error> {
    let mut rtc = telemetry::Rtc::new();
    for _ in 0..1024 {
        if let Some(utc) = rtc.poll(b, c, hz)? {
            return Ok(utc);
        }
        c.0 = c.0.saturating_add(hz / 500);
    }
    panic!("RTC did not finish within its half-second contract")
}
#[test]
fn rtc_reload_preserves_power_fields_and_calendar_validation_prevents_fabricated_dates() {
    let mut b = Bus::default();
    let mut c = Clock(0);
    let seconds = read_rtc(&mut b, &mut c, 13_000_000).unwrap();
    assert_eq!(
        gen_hal::status::utc_date(seconds).unwrap(),
        gen_hal::status::Date {
            year: 2026,
            month: 11,
            day: 8,
            hour: 12,
            minute: 54
        }
    );
    assert_eq!(seconds % 60, 17);
    assert_eq!(b.writes, [(0xa08, 0x4321), (0xa42, 1)]);
    b.values.insert(0xa1c, 2);
    b.values.insert(0xa18, 30);
    assert_eq!(read_rtc(&mut b, &mut c, 13_000_000), Err(Error::Invalid));
    let mut b = Bus::default();
    b.values.insert(8, 0x5630);
    assert_eq!(read_rtc(&mut b, &mut c, 13_000_000), Err(Error::Identity));
    assert!(b.writes.is_empty());
    b.values.insert(8, 0x5640);
    b.values.insert(0xa08, 0x4341);
    b.stuck = true;
    assert_eq!(read_rtc(&mut b, &mut c, 13_000_000), Err(Error::Timeout));
    assert_eq!(b.writes, [(0xa08, 0x4361), (0xa42, 1)]);
}
#[test]
fn rtc_accepts_power_bit_clear_and_ignores_only_reserved_calendar_bits() {
    let mut b = Bus::default();
    b.values.insert(0xa08, 0x4300);
    for (register, mask) in [
        (0xa12, 0x3f),
        (0xa14, 0x3f),
        (0xa16, 0x1f),
        (0xa18, 0x1f),
        (0xa1c, 0x0f),
        (0xa1e, 0x7f),
    ] {
        *b.values.get_mut(&register).unwrap() |= !mask;
    }
    let utc = read_rtc(&mut b, &mut Clock(0), 13_000_000).unwrap();
    assert_eq!(gen_hal::status::utc_date(utc).unwrap().year, 2026);
    assert_eq!(utc % 60, 17);
    assert_eq!(b.writes, [(0xa08, 0x4320), (0xa42, 1)]);
}
#[test]
fn rtc_waits_after_reload_without_spinning_or_rejecting_initial_cbusy() {
    let mut b = Bus::default();
    b.values.insert(0xa08, 0x4340);
    b.stuck = true;
    let mut c = Clock(0);
    let mut rtc = telemetry::Rtc::new();
    let hz = 13_000_000;
    for _ in 0..3 {
        assert_eq!(rtc.poll(&mut b, &mut c, hz), Ok(None));
    }
    assert_eq!(b.writes, [(0xa08, 0x4360), (0xa42, 1)]);
    // Original firmware permits 500 ms. Forty ms cannot be called a timeout;
    // each poll samples at most once and leaves the caller to service the UI.
    c.0 += hz / 25;
    let before = c.0;
    assert_eq!(rtc.poll(&mut b, &mut c, hz), Ok(None));
    assert!(c.0 - before < 10_000);
    b.stuck = false;
    for _ in 0..7 {
        c.0 += hz / 1000;
        if let Some(utc) = rtc.poll(&mut b, &mut c, hz).unwrap() {
            assert_eq!(utc % 60, 17);
            assert_eq!(b.writes.len(), 2);
            assert_eq!(rtc.poll(&mut b, &mut c, hz), Ok(None));
            return;
        }
    }
    panic!("Ready RTC did not yield its calendar")
}
#[test]
fn battery_request_preserves_other_channels_and_only_ready_plausible_samples_are_returned() {
    let mut b = Bus::default();
    let mut c = Clock(0);
    telemetry::start_battery(&mut b, &mut c, 13_000_000).unwrap();
    assert_eq!(b.writes, [(0x7ec, 0x21)]);
    assert_eq!(
        telemetry::battery(&mut b, &mut c, 13_000_000),
        Ok(Some(4119))
    );
    b.values.insert(0x7b8, 25000);
    assert_eq!(telemetry::battery(&mut b, &mut c, 13_000_000), Ok(None));
    b.values.insert(0x7b8, 0xffff);
    assert_eq!(
        telemetry::battery(&mut b, &mut c, 13_000_000),
        Err(Error::Invalid)
    );
    b.fail = Some(0x7b8);
    assert_eq!(
        telemetry::battery(&mut b, &mut c, 13_000_000),
        Err(Error::Transport)
    );
    let mut b = Bus::default();
    assert_eq!(
        telemetry::start_battery(&mut b, &mut c, 0),
        Err(Error::Invalid)
    );
    assert!(b.writes.is_empty());
}
