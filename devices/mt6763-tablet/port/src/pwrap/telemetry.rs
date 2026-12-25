//! Exact MT6356 RTC shadow reload and channel-0 AP battery ADC. No charger,
//! oscillator, voltage, calibration or RTC-time programming is exposed.
use super::{COMMAND, Counter, Error, Reader, Registers};
use gen_hal::status::{Date, unix_seconds};
pub const RTC_FIELDS: [u32; 6] = [0xa12, 0xa14, 0xa16, 0xa18, 0xa1c, 0xa1e];
pub const BATTERY_RESULT: u32 = 0x7b8;
pub const BATTERY_REQUEST: u32 = 0x7ec;
fn identity(r: &mut impl Registers, c: &mut impl Counter, hz: u64) -> Result<(), Error> {
    if !(1_000_000..=1_000_000_000).contains(&hz) {
        return Err(Error::Invalid);
    }
    if Reader::read_address(r, c, hz, 8)? != 0x5640 {
        return Err(Error::Identity);
    }
    Ok(())
}
fn read(r: &mut impl Registers, c: &mut impl Counter, hz: u64, address: u32) -> Result<u16, Error> {
    Reader::read_address(r, c, hz, address)
}
fn write(
    r: &mut impl Registers,
    c: &mut impl Counter,
    hz: u64,
    address: u32,
    value: u16,
) -> Result<(), Error> {
    Reader::wait(r, c, hz, false)?;
    r.write(COMMAND, 1 << 31 | ((address >> 1) << 16) | u32::from(value))?;
    Reader::wait(r, c, hz, false)?;
    Ok(())
}
/// The original RTC reload allows 500 ms for the 32-kHz clock domain. Model
/// that as deferred work, never a long IRQ-masked spin in the UI thread.
pub struct Rtc {
    phase: Phase,
    hz: u64,
    deadline: u64,
    next_probe: u64,
    fields: [u16; 6],
    last: Phase,
    bbpu: Option<u16>,
}
#[derive(Clone, Copy)]
enum Phase {
    Identity,
    Reload,
    Trigger,
    Wait,
    Field(usize),
    Finished,
}
impl Default for Rtc {
    fn default() -> Self {
        Self::new()
    }
}
impl Rtc {
    pub const fn new() -> Self {
        Self {
            phase: Phase::Identity,
            hz: 0,
            deadline: 0,
            next_probe: 0,
            fields: [0; 6],
            last: Phase::Identity,
            bbpu: None,
        }
    }
    /// Each call performs at most one bounded PMIC step. A finished/failed
    /// sampler never retries writes; the owner explicitly starts a fresh sample.
    pub fn poll(
        &mut self,
        r: &mut impl Registers,
        c: &mut impl Counter,
        hz: u64,
    ) -> Result<Option<u64>, Error> {
        if !matches!(self.phase, Phase::Finished) {
            self.last = self.phase;
        }
        let result = self.step(r, c, hz);
        if result.is_err() {
            self.phase = Phase::Finished;
        }
        result
    }
    pub fn diagnostic(&self) -> u32 {
        let stage = match self.last {
            Phase::Identity => 1,
            Phase::Reload => 2,
            Phase::Trigger => 3,
            Phase::Wait => 4,
            Phase::Field(i) => 5 + i as u32,
            Phase::Finished => 0,
        };
        stage << 16 | u32::from(self.bbpu.unwrap_or(u16::MAX))
    }
    fn step(
        &mut self,
        r: &mut impl Registers,
        c: &mut impl Counter,
        hz: u64,
    ) -> Result<Option<u64>, Error> {
        if !(1_000_000..=1_000_000_000).contains(&hz) || (self.hz != 0 && self.hz != hz) {
            return Err(Error::Invalid);
        }
        match self.phase {
            Phase::Identity => {
                identity(r, c, hz)?;
                self.hz = hz;
                self.phase = Phase::Reload;
            }
            Phase::Reload => {
                // Mirror the exact getter: read BBPU, request shadow reload,
                // trigger, THEN wait. Neither power bit0 nor initial CBUSY
                // authorizes rejecting an otherwise valid clock sample.
                let original = read(r, c, hz, 0xa08)?;
                self.bbpu = Some(original);
                write(r, c, hz, 0xa08, original | 0x4320)?;
                self.phase = Phase::Trigger;
            }
            Phase::Trigger => {
                write(r, c, hz, 0xa42, 1)?;
                let now = c.now();
                self.deadline = now.saturating_add(hz / 2);
                self.next_probe = now.saturating_add(hz / 1000);
                self.phase = Phase::Wait;
            }
            Phase::Wait => {
                let now = c.now();
                if now < self.next_probe {
                    return Ok(None);
                }
                let bbpu = read(r, c, hz, 0xa08)?;
                self.bbpu = Some(bbpu);
                if bbpu & 0x40 == 0 {
                    self.phase = Phase::Field(0);
                } else if now >= self.deadline {
                    return Err(Error::Timeout);
                } else {
                    self.next_probe = now.saturating_add(hz / 1000);
                }
            }
            Phase::Field(index) => {
                self.fields[index] = read(r, c, hz, RTC_FIELDS[index])?;
                if index + 1 == RTC_FIELDS.len() {
                    self.phase = Phase::Finished;
                    return calendar(self.fields).map(Some);
                }
                self.phase = Phase::Field(index + 1);
            }
            Phase::Finished => {}
        }
        Ok(None)
    }
}
fn calendar(fields: [u16; 6]) -> Result<u64, Error> {
    let [second, minute, hour, day, month, year] = fields;
    let (second, minute, hour, day, month, year) = (
        second & 0x3f,
        minute & 0x3f,
        hour & 0x1f,
        day & 0x1f,
        month & 0xf,
        year & 0x7f,
    );
    if second > 59 || minute > 59 || hour > 23 {
        return Err(Error::Invalid);
    }
    unix_seconds(
        Date {
            year: 1968 + year,
            month: month as u8,
            day: day as u8,
            hour: hour as u8,
            minute: minute as u8,
        },
        second as u8,
    )
    .ok_or(Error::Invalid)
}
pub fn start_battery(r: &mut impl Registers, c: &mut impl Counter, hz: u64) -> Result<(), Error> {
    identity(r, c, hz)?;
    let request = read(r, c, hz, BATTERY_REQUEST)?;
    write(r, c, hz, BATTERY_REQUEST, request | 1)
}
pub fn battery(
    r: &mut impl Registers,
    c: &mut impl Counter,
    hz: u64,
) -> Result<Option<u16>, Error> {
    if !(1_000_000..=1_000_000_000).contains(&hz) {
        return Err(Error::Invalid);
    }
    let raw = read(r, c, hz, BATTERY_RESULT)?;
    if raw & 0x8000 == 0 {
        return Ok(None);
    }
    let millivolts = u32::from(raw & 0x7fff) * 3 * 1800 / 32768;
    if !(2500..=4600).contains(&millivolts) {
        return Err(Error::Invalid);
    }
    Ok(Some(millivolts as u16))
}
