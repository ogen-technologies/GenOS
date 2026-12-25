//! Bounded public telemetry for the full-runtime qualification. No I/O.
use crate::{eta6963::Sensors, thermal};

#[derive(Clone, Copy, Default)]
pub struct Window {
    pub count: u32,
    pub first: u64,
    pub last: u64,
    pub voltage: [u16; 2],
    pub temperature: [i16; 2],
    pub current: [i32; 2],
    pub current_sum: i64,
    pub status_and: u8,
    pub status_or: u8,
    pub fault_or: u8,
    pub input_valid: bool,
}

#[derive(Default)]
pub struct Observation {
    pub windows: [Window; 4],
    pub failed: bool,
    last: Option<u64>,
    pub max_gap: u64,
    extended: bool,
}
impl Observation {
    pub fn extended() -> Self {
        Self {
            extended: true,
            ..Self::default()
        }
    }
    pub fn sample(&mut self, phase: usize, sample: Sensors) {
        if self.failed || self.last == Some(sample.observed_at) {
            return;
        }
        if phase >= self.windows.len() || self.last.is_some_and(|at| sample.observed_at < at) {
            self.failed = true;
            return;
        }
        let Ok(temp) = thermal::estimate(
            sample.thermistor_mv,
            sample.thermistor_supply_mv,
            sample.current_ua,
        ) else {
            self.failed = true;
            return;
        };
        let w = &mut self.windows[phase];
        if w.count >= if self.extended { 256 } else { 64 } {
            self.failed = true;
            return;
        }
        if let Some(last) = self.last {
            self.max_gap = self.max_gap.max(sample.observed_at - last);
        }
        self.last = Some(sample.observed_at);
        let t = temp.celsius;
        if w.count == 0 {
            w.first = sample.observed_at;
            w.voltage = [sample.voltage_mv; 2];
            w.temperature = [t; 2];
            w.current = [sample.current_ua; 2];
            w.status_and = sample.status;
            w.input_valid = true;
        }
        w.last = sample.observed_at;
        w.count += 1;
        w.voltage = [
            w.voltage[0].min(sample.voltage_mv),
            w.voltage[1].max(sample.voltage_mv),
        ];
        w.temperature = [w.temperature[0].min(t), w.temperature[1].max(t)];
        w.current = [
            w.current[0].min(sample.current_ua),
            w.current[1].max(sample.current_ua),
        ];
        w.current_sum += i64::from(sample.current_ua);
        w.status_and &= sample.status;
        w.status_or |= sample.status;
        w.fault_or |= sample.fault;
        w.input_valid &= sample.input_status & 0x84 == 0x80;
    }
}
const _: () = assert!(core::mem::size_of::<Observation>() <= 256);
