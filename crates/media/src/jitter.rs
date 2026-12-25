//! Fixed-capacity playout for one negotiated constant-duration audio stream.
//! Authentication, replay checking and codec validation happen before enqueue.
//! This owner never invents audio: a missing frame is returned to the codec's
//! packet-loss concealment policy. Deadlines are caller-supplied milliseconds.

use crate::{Error, rtp::Packet};
use zeroize::Zeroize;

pub const MAX_PAYLOAD: usize = 2048;
pub const DEFAULT_SLOTS: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Configuration {
    pub generation: u64,
    pub ssrc: u32,
    pub payload_type: u8,
    pub clock_hz: u32,
    pub frame_ms: u16,
    pub target_delay_ms: u16,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Statistics {
    pub accepted: u64,
    pub duplicate: u64,
    pub late: u64,
    pub too_early: u64,
    pub played: u64,
    pub missing: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Playout {
    Idle,
    Pending {
        at_ms: u64,
    },
    Frame {
        length: usize,
        sequence: u16,
        timestamp: u32,
    },
    Missing {
        sequence: u16,
        timestamp: u32,
    },
}
#[derive(Clone, Copy)]
struct Slot {
    data: [u8; MAX_PAYLOAD],
    length: usize,
    sequence: u16,
    timestamp: u32,
    occupied: bool,
}
impl Slot {
    const EMPTY: Self = Self {
        data: [0; MAX_PAYLOAD],
        length: 0,
        sequence: 0,
        timestamp: 0,
        occupied: false,
    };
    fn clear(&mut self) {
        self.data.zeroize();
        self.length = 0;
        self.sequence = 0;
        self.timestamp = 0;
        self.occupied = false;
    }
}
pub struct Buffer<const N: usize = DEFAULT_SLOTS> {
    config: Configuration,
    slots: [Slot; N],
    expected: Option<u16>,
    timestamp: u32,
    next_at: u64,
    last_now: u64,
    frame_ticks: u32,
    consecutive_missing: usize,
    statistics: Statistics,
}
impl<const N: usize> Buffer<N> {
    pub fn new(config: Configuration) -> Result<Self, Error> {
        if !(2..=64).contains(&N)
            || config.payload_type > 127
            || config.clock_hz == 0
            || !(1..=200).contains(&config.frame_ms)
            || config.target_delay_ms > 1000
            || usize::from(config.target_delay_ms) > usize::from(config.frame_ms) * (N - 1)
        {
            return Err(Error::Syntax);
        }
        let product = u64::from(config.clock_hz) * u64::from(config.frame_ms);
        if product % 1000 != 0 || product / 1000 == 0 || product / 1000 > u64::from(u32::MAX) {
            return Err(Error::Syntax);
        }
        Ok(Self {
            config,
            slots: [Slot::EMPTY; N],
            expected: None,
            timestamp: 0,
            next_at: 0,
            last_now: 0,
            frame_ticks: (product / 1000) as u32,
            consecutive_missing: 0,
            statistics: Statistics::default(),
        })
    }
    pub const fn statistics(&self) -> Statistics {
        self.statistics
    }
    pub fn deadline(&self) -> Option<u64> {
        self.expected.map(|_| self.next_at)
    }
    pub fn queued(&self) -> usize {
        self.slots.iter().filter(|slot| slot.occupied).count()
    }

    pub fn push(&mut self, generation: u64, now_ms: u64, packet: Packet<'_>) -> Result<(), Error> {
        self.check_time(generation, now_ms)?;
        if packet.header.ssrc != self.config.ssrc
            || packet.header.payload_type != self.config.payload_type
        {
            return Err(Error::WrongSource);
        }
        if packet.payload.len() > MAX_PAYLOAD {
            return Err(Error::Capacity);
        }
        if let Some(expected) = self.expected {
            // RTP sequence arithmetic is explicitly modulo 2^16; the admitted
            // window is <=64, safely below the serial-number half range.
            let distance = packet.header.sequence.wrapping_sub(expected) as i16;
            if distance < 0 {
                self.statistics.late = self.statistics.late.saturating_add(1);
                return Err(Error::Late);
            }
            if distance as usize >= N {
                self.statistics.too_early = self.statistics.too_early.saturating_add(1);
                return Err(Error::TooEarly);
            }
            if self
                .slots
                .iter()
                .any(|slot| slot.occupied && slot.sequence == packet.header.sequence)
            {
                self.statistics.duplicate = self.statistics.duplicate.saturating_add(1);
                return Err(Error::Duplicate);
            }
        }
        let initial_deadline = now_ms
            .checked_add(u64::from(self.config.target_delay_ms))
            .ok_or(Error::Exhausted)?;
        let slot = self
            .slots
            .iter_mut()
            .find(|slot| !slot.occupied)
            .ok_or(Error::Capacity)?;
        slot.data[..packet.payload.len()].copy_from_slice(packet.payload);
        slot.length = packet.payload.len();
        slot.sequence = packet.header.sequence;
        slot.timestamp = packet.header.timestamp;
        slot.occupied = true;
        if self.expected.is_none() {
            self.expected = Some(packet.header.sequence);
            self.timestamp = packet.header.timestamp;
            self.next_at = initial_deadline;
            self.consecutive_missing = 0;
        }
        self.statistics.accepted = self.statistics.accepted.saturating_add(1);
        Ok(())
    }

    /// Produces at most one frame per call. An undersized output does not consume
    /// the queued frame or its deadline. The caller bounds its own catch-up loop.
    pub fn pop(
        &mut self,
        generation: u64,
        now_ms: u64,
        output: &mut [u8],
    ) -> Result<Playout, Error> {
        self.check_time(generation, now_ms)?;
        let Some(sequence) = self.expected else {
            return Ok(Playout::Idle);
        };
        if now_ms < self.next_at {
            return Ok(Playout::Pending {
                at_ms: self.next_at,
            });
        }
        let next_at = self
            .next_at
            .checked_add(u64::from(self.config.frame_ms))
            .ok_or(Error::Exhausted)?;
        let result = if let Some(slot) = self
            .slots
            .iter_mut()
            .find(|slot| slot.occupied && slot.sequence == sequence)
        {
            let target = output.get_mut(..slot.length).ok_or(Error::Capacity)?;
            target.copy_from_slice(&slot.data[..slot.length]);
            let result = Playout::Frame {
                length: slot.length,
                sequence,
                timestamp: slot.timestamp,
            };
            self.timestamp = slot.timestamp;
            slot.clear();
            self.consecutive_missing = 0;
            self.statistics.played = self.statistics.played.saturating_add(1);
            result
        } else {
            self.consecutive_missing += 1;
            self.statistics.missing = self.statistics.missing.saturating_add(1);
            Playout::Missing {
                sequence,
                timestamp: self.timestamp,
            }
        };
        // RTP timestamp/sequence wrap is defined by the wire format.
        self.expected = Some(sequence.wrapping_add(1));
        self.timestamp = self.timestamp.wrapping_add(self.frame_ticks);
        self.next_at = next_at;
        // Stop requesting concealment indefinitely during DTX or a dead source.
        // New admitted input reanchors playout without a periodic idle wakeup.
        if self.consecutive_missing >= N && self.queued() == 0 {
            self.expected = None;
        }
        Ok(result)
    }
    pub fn clear(&mut self) {
        for slot in &mut self.slots {
            slot.clear();
        }
        self.expected = None;
        self.timestamp = 0;
        self.next_at = 0;
        self.consecutive_missing = 0;
    }
    fn check_time(&mut self, generation: u64, now_ms: u64) -> Result<(), Error> {
        if generation != self.config.generation {
            return Err(Error::WrongSource);
        }
        if now_ms < self.last_now {
            self.clear();
            return Err(Error::ClockRollback);
        }
        self.last_now = now_ms;
        Ok(())
    }
}
impl<const N: usize> Drop for Buffer<N> {
    fn drop(&mut self) {
        self.clear();
    }
}
