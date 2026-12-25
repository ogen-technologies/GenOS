//! Deferred complete metrology set. The WACS2 lease spans every in-flight
//! transaction and is quarantined on transport failure, never handed to GPU.
use super::{
    pmic_owner,
    power_bus::{Bus, Role},
};
use ogen_t40_port::{
    eta6963::{Error, service::Measurements},
    pwrap::{
        analog::{Adc, Channel, Sample},
        gauge::{Current, Sample as Gauge},
    },
};
enum Phase {
    Acquire,
    Adc(Channel),
    Gauge,
    Complete,
    Failed,
}
pub(super) struct Sampler {
    phase: Phase,
    lease: Option<pmic_owner::Lease>,
    bus: Bus,
    adc: Adc,
    gauge: Current,
    values: [u16; 3],
    raw: [u16; 4],
    gauge_control: (u16, u16),
    began: u64,
    observed: u64,
    last: u64,
    maximum_gap: u64,
}
impl Sampler {
    pub(super) fn new(now: u64) -> Self {
        Self {
            phase: Phase::Acquire,
            lease: None,
            bus: Bus::new(Role::Adc(Channel::Battery)),
            adc: Adc::new(Channel::Battery),
            gauge: Current::new(),
            values: [0; 3],
            raw: [0; 4],
            gauge_control: (0, 0),
            began: now,
            observed: now,
            last: now,
            maximum_gap: 0,
        }
    }
    pub(super) fn raw(&self) -> ([u16; 4], (u16, u16)) {
        (self.raw, self.gauge_control)
    }
    fn failed(&mut self, cause: u32, now: u64) -> Error {
        let (phase, detail) = match self.phase {
            Phase::Acquire => (0, (0, 0)),
            Phase::Adc(channel) => (1 + u64::from(channel.request_bit()), self.adc.diagnostic()),
            Phase::Gauge => (0x1000, self.gauge.diagnostic()),
            Phase::Complete | Phase::Failed => (0xffff, (0, 0)),
        };
        super::trace::record(0x482, u64::from(cause), now.wrapping_sub(self.began));
        super::trace::record(0x484, self.maximum_gap, now.wrapping_sub(self.observed));
        super::trace::record(
            0x483,
            phase | u64::from(detail.0) << 32,
            u64::from(detail.1) | u64::from(self.lease.is_some()) << 32,
        );
        if let Some(lease) = self.lease.take() {
            core::mem::forget(lease);
        }
        self.phase = Phase::Failed;
        Error::Transport
    }
    pub(super) fn poll(&mut self, now: u64) -> Result<Option<Measurements>, Error> {
        if matches!(self.phase, Phase::Failed | Phase::Complete) {
            return Err(Error::Protocol);
        }
        self.maximum_gap = self.maximum_gap.max(now.wrapping_sub(self.last));
        self.last = now;
        if now.wrapping_sub(self.began) >= super::super::HZ / 4 {
            return Err(self.failed(0x100, now));
        }
        match self.phase {
            Phase::Acquire => {
                if let Some(lease) = pmic_owner::take() {
                    self.lease = Some(lease);
                    self.observed = now;
                    self.phase = Phase::Adc(Channel::Battery);
                }
            }
            Phase::Adc(channel) => match self.adc.poll(&mut self.bus, now) {
                Ok(Some(value)) => self.analog_complete(channel, value),
                Ok(None) => {}
                Err(error) => return Err(self.failed(error as u32 + 1, now)),
            },
            Phase::Gauge => match self.gauge.poll(&mut self.bus, now) {
                Ok(Some(value)) => return Ok(Some(self.complete(value))),
                Ok(None) => {}
                Err(error) => return Err(self.failed(error as u32 + 1, now)),
            },
            Phase::Complete | Phase::Failed => unreachable!(),
        }
        Ok(None)
    }
    fn analog_complete(&mut self, channel: Channel, value: Sample) {
        let (index, next) = match channel {
            Channel::Battery => (0, Some(Channel::Thermistor)),
            Channel::Thermistor => (1, Some(Channel::ThermistorSupply)),
            Channel::ThermistorSupply => (2, None),
        };
        self.values[index] = value.reference_millivolts();
        self.raw[index] = value.raw;
        if let Some(channel) = next {
            self.adc = Adc::new(channel);
            self.bus = Bus::new(Role::Adc(channel));
            self.phase = Phase::Adc(channel);
        } else {
            self.bus = Bus::new(Role::Gauge);
            self.phase = Phase::Gauge;
        }
    }
    fn complete(&mut self, value: Gauge) -> Measurements {
        self.raw[3] = value.raw;
        self.gauge_control = (value.initial_control, value.final_control);
        self.phase = Phase::Complete;
        self.lease.take();
        Measurements {
            observed_at: self.observed,
            voltage_mv: self.values[0],
            thermistor_mv: self.values[1],
            supply_mv: self.values[2],
            current_ua: value.reference_microamps(),
        }
    }
}
impl Drop for Sampler {
    fn drop(&mut self) {
        // Dropping unfinished sampling cannot release an outstanding WACS2
        // transaction. Normal completion has already released the lease.
        if let Some(lease) = self.lease.take() {
            core::mem::forget(lease);
        }
    }
}
const _: () = assert!(core::mem::size_of::<Sampler>() <= 384);
