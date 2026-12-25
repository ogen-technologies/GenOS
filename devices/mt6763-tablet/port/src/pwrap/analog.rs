//! Exact MT6356 ADC descriptors from the retained board kernel. Only
//! measurement requests; no ADC calibration, reference, clock or power write.
//! Keep the exclusive WACS2 lease until completion; quarantine it on error.
use super::{Error, Registers, transaction::Transaction};
const HZ: u64 = 13_000_000;
const REQUEST: u16 = 0x7ec;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Battery,
    Thermistor,
    ThermistorSupply,
}
impl Channel {
    pub const fn request_bit(self) -> u16 {
        match self {
            Self::Battery => 1,
            Self::Thermistor => 8,
            Self::ThermistorSupply => 1 << 11,
        }
    }
    pub const fn result_address(self) -> u16 {
        match self {
            Self::Battery => 0x7b8,
            Self::Thermistor => 0x78c,
            Self::ThermistorSupply => 0x79c,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub channel: Channel,
    pub raw: u16,
    pub request_before: u16,
}
impl Sample {
    /// Retained ADC scaling, not a calibrated cell voltage or temperature.
    /// Thermistor voltage requires a separate verified pull-up/curve model.
    pub const fn reference_millivolts(self) -> u16 {
        match self.channel {
            Channel::Battery => ((self.raw & 0x7fff) as u32 * 5400 / 32768) as u16,
            Channel::Thermistor | Channel::ThermistorSupply => {
                ((self.raw & 0xfff) as u32 * 3600 / 4096) as u16
            }
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Phase {
    Identity = 1,
    Request,
    Trigger,
    Ready,
    Complete,
}
#[must_use = "Retain the WACS2 lease until completion; quarantine it on failure"]
pub struct Adc {
    channel: Channel,
    phase: Phase,
    pending: Option<Transaction>,
    request: u16,
    raw: u16,
    began: Option<u64>,
    triggered: u64,
    last: u64,
    polls: u16,
    failed: Option<Error>,
}
impl Adc {
    pub const fn new(channel: Channel) -> Self {
        Self {
            channel,
            phase: Phase::Identity,
            pending: None,
            request: 0,
            raw: 0,
            began: None,
            triggered: 0,
            last: 0,
            polls: 0,
            failed: None,
        }
    }
    pub fn diagnostic(&self) -> (u8, u16) {
        (self.phase as u8, self.raw)
    }
    pub fn poll(&mut self, r: &mut impl Registers, now: u64) -> Result<Option<Sample>, Error> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        let result = self.step(r, now);
        if let Err(error) = result {
            self.failed = Some(error);
        }
        result
    }
    fn step(&mut self, r: &mut impl Registers, now: u64) -> Result<Option<Sample>, Error> {
        if self.phase == Phase::Complete {
            return Ok(Some(Sample {
                channel: self.channel,
                raw: self.raw,
                request_before: self.request,
            }));
        }
        if self.began.is_some() && now.wrapping_sub(self.last) > i64::MAX as u64 {
            return Err(Error::Invalid);
        }
        let start = *self.began.get_or_insert(now);
        self.last = now;
        self.polls += 1;
        if self.polls > 4096 || now.wrapping_sub(start) >= HZ / 20 {
            return Err(Error::Timeout);
        }
        // Defer the first ready sample; do not spin on a conversion in the
        // caller's UI/service cadence. A frozen counter still hits poll cap.
        if self.phase == Phase::Ready && now.wrapping_sub(self.triggered) < HZ / 1000 {
            return Ok(None);
        }
        if self.pending.is_none() {
            self.pending = Some(match self.phase {
                Phase::Identity => Transaction::read(8, now),
                Phase::Request => Transaction::read(REQUEST, now),
                Phase::Trigger => {
                    Transaction::write(REQUEST, self.request | self.channel.request_bit(), now)
                }
                Phase::Ready => Transaction::read(self.channel.result_address(), now),
                Phase::Complete => unreachable!(),
            });
        }
        let Some(value) = self.pending.as_mut().unwrap().poll(r, now)? else {
            return Ok(None);
        };
        self.pending = None;
        self.phase = match self.phase {
            Phase::Identity => {
                if value != 0x5640 {
                    return Err(Error::Identity);
                }
                Phase::Request
            }
            Phase::Request => {
                if value == u16::MAX {
                    return Err(Error::Unavailable);
                }
                self.request = value;
                Phase::Trigger
            }
            Phase::Trigger => {
                self.triggered = now;
                Phase::Ready
            }
            Phase::Ready => {
                self.raw = value;
                if value & 0x8000 == 0 {
                    return Ok(None);
                }
                if self.channel != Channel::Battery && value & 0x7000 != 0 {
                    return Err(Error::Unavailable);
                }
                Phase::Complete
            }
            Phase::Complete => unreachable!(),
        };
        Ok(None)
    }
}
const _: () = assert!(core::mem::size_of::<Adc>() <= 160);
