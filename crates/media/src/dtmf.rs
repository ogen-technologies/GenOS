//! RTP telephone-event payload (RFC 4733), separate from RTP sequence numbers.

use crate::Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Event {
    /// Telephone events 0–15: digits, star/hash and A–D.
    pub code: u8,
    pub end: bool,
    /// Attenuation in dBm0, represented as its nonnegative magnitude.
    pub volume: u8,
    /// Duration in the negotiated event clock, not milliseconds.
    pub duration: u16,
}
impl Event {
    pub fn parse(input: &[u8]) -> Result<Self, Error> {
        if input.len() != 4 {
            return Err(Error::Syntax);
        }
        if input[0] > 15 || input[1] & 0x40 != 0 {
            return Err(Error::Syntax);
        }
        Ok(Self {
            code: input[0],
            end: input[1] & 0x80 != 0,
            volume: input[1] & 0x3f,
            duration: u16::from_be_bytes([input[2], input[3]]),
        })
    }
    pub fn encode(self) -> Result<[u8; 4], Error> {
        if self.code > 15 || self.volume > 63 {
            return Err(Error::Syntax);
        }
        let duration = self.duration.to_be_bytes();
        Ok([
            self.code,
            self.volume | if self.end { 0x80 } else { 0 },
            duration[0],
            duration[1],
        ])
    }
    pub fn from_key(key: char, end: bool, volume: u8, duration: u16) -> Result<Self, Error> {
        let code = match key {
            '0'..='9' => key as u8 - b'0',
            '*' => 10,
            '#' => 11,
            'A'..='D' => key as u8 - b'A' + 12,
            _ => return Err(Error::Syntax),
        };
        let event = Self {
            code,
            end,
            volume,
            duration,
        };
        event.encode()?;
        Ok(event)
    }
}

/// De-duplicates repeated end packets by event identity (SSRC is owned by the
/// session). A late start packet cannot re-open an already completed event.
#[derive(Default)]
pub struct Receiver {
    current: Option<(u32, Event)>,
}
impl Receiver {
    pub fn receive(&mut self, timestamp: u32, event: Event) -> Result<bool, Error> {
        event.encode()?;
        if let Some((last_timestamp, last)) = self.current {
            // RFC RTP timestamps are serial numbers modulo 2^32.
            let distance = timestamp.wrapping_sub(last_timestamp) as i32;
            if distance < 0 {
                return Err(Error::Late);
            }
            if distance == 0 {
                if event.code != last.code {
                    return Err(Error::Syntax);
                }
                if event.duration < last.duration || (last.end && !event.end) {
                    return Err(Error::Late);
                }
                if last.end {
                    return Ok(false);
                }
            }
        }
        self.current = Some((timestamp, event));
        Ok(event.end)
    }
    pub fn reset(&mut self) {
        self.current = None;
    }
}
