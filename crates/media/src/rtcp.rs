//! RTCP packet boundaries and sender/receiver reports, RFC 3550 section 6.

use crate::Error;

#[derive(Clone, Copy)]
pub struct Packet<'a> {
    pub kind: u8,
    pub count: u8,
    pub payload: &'a [u8],
}
pub struct Compound<'a> {
    remaining: &'a [u8],
    first: bool,
    reduced_size: bool,
    failed: bool,
}
impl<'a> Compound<'a> {
    /// `reduced_size` must be negotiated; ordinary compound packets begin with
    /// SR or RR. SDES/CNAME membership is checked by the session owner.
    pub const fn new(input: &'a [u8], reduced_size: bool) -> Self {
        Self {
            remaining: input,
            first: true,
            reduced_size,
            failed: false,
        }
    }
}
impl<'a> Iterator for Compound<'a> {
    type Item = Result<Packet<'a>, Error>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining.is_empty() || self.failed {
            return None;
        }
        let result = (|| {
            let bytes = self.remaining;
            if bytes.len() < 4 {
                return Err(Error::Truncated);
            }
            if bytes[0] >> 6 != 2 {
                return Err(Error::Version);
            }
            let kind = bytes[1];
            if !(192..=223).contains(&kind) {
                return Err(Error::Syntax);
            }
            if self.first && !self.reduced_size && kind != 200 && kind != 201 {
                return Err(Error::Syntax);
            }
            let count = bytes[0] & 0x1f;
            let length = (usize::from(u16::from_be_bytes([bytes[2], bytes[3]])) + 1) * 4;
            let packet = bytes.get(..length).ok_or(Error::Truncated)?;
            let mut end = length;
            if bytes[0] & 0x20 != 0 {
                if length != bytes.len() {
                    return Err(Error::Syntax);
                }
                let padding = usize::from(*packet.last().ok_or(Error::Truncated)?);
                if padding == 0 || padding % 4 != 0 || padding > length - 4 {
                    return Err(Error::Syntax);
                }
                end -= padding;
            }
            let payload = &packet[4..end];
            let min = match kind {
                200 => 24 + usize::from(count) * 24,
                201 => 4 + usize::from(count) * 24,
                202 | 203 => usize::from(count) * 4,
                204 => 8,
                _ => 0,
            };
            if payload.len() < min {
                return Err(Error::Truncated);
            }
            self.remaining = &bytes[length..];
            self.first = false;
            Ok(Packet {
                kind,
                count,
                payload,
            })
        })();
        if result.is_err() {
            self.failed = true;
        }
        Some(result)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Report {
    pub ssrc: u32,
    pub fraction_lost: u8,
    pub cumulative_lost: i32,
    pub extended_highest_sequence: u32,
    pub jitter: u32,
    pub last_sender_report: u32,
    pub delay_since_last_report: u32,
}
impl Report {
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() != 24 {
            return Err(Error::Syntax);
        }
        let loss = i32::from_be_bytes([
            if bytes[5] & 0x80 != 0 { 0xff } else { 0 },
            bytes[5],
            bytes[6],
            bytes[7],
        ]);
        Ok(Self {
            ssrc: word(&bytes[..4]),
            fraction_lost: bytes[4],
            cumulative_lost: loss,
            extended_highest_sequence: word(&bytes[8..12]),
            jitter: word(&bytes[12..16]),
            last_sender_report: word(&bytes[16..20]),
            delay_since_last_report: word(&bytes[20..24]),
        })
    }
    pub fn encode(self, bytes: &mut [u8]) -> Result<(), Error> {
        if bytes.len() < 24 {
            return Err(Error::Capacity);
        }
        if !(-8_388_608..=8_388_607).contains(&self.cumulative_lost) {
            return Err(Error::Syntax);
        }
        bytes[..4].copy_from_slice(&self.ssrc.to_be_bytes());
        bytes[4] = self.fraction_lost;
        bytes[5..8].copy_from_slice(&self.cumulative_lost.to_be_bytes()[1..]);
        bytes[8..12].copy_from_slice(&self.extended_highest_sequence.to_be_bytes());
        bytes[12..16].copy_from_slice(&self.jitter.to_be_bytes());
        bytes[16..20].copy_from_slice(&self.last_sender_report.to_be_bytes());
        bytes[20..24].copy_from_slice(&self.delay_since_last_report.to_be_bytes());
        Ok(())
    }
}
impl Packet<'_> {
    pub fn reports(&self) -> Result<impl Iterator<Item = Result<Report, Error>> + '_, Error> {
        let offset = match self.kind {
            200 => 24,
            201 => 4,
            _ => return Err(Error::Syntax),
        };
        let end = offset + usize::from(self.count) * 24;
        let reports = self.payload.get(offset..end).ok_or(Error::Truncated)?;
        Ok(reports.chunks_exact(24).map(Report::parse))
    }
}

/// Writes one RR. The session adds SDES/CNAME for a full compound packet.
pub fn encode_receiver_report(
    ssrc: u32,
    reports: &[Report],
    output: &mut [u8],
) -> Result<usize, Error> {
    if reports.len() > 31 {
        return Err(Error::Capacity);
    }
    let length = 8 + 24 * reports.len();
    let output = output.get_mut(..length).ok_or(Error::Capacity)?;
    output[0] = 0x80 | reports.len() as u8;
    output[1] = 201;
    output[2..4].copy_from_slice(&((length / 4 - 1) as u16).to_be_bytes());
    output[4..8].copy_from_slice(&ssrc.to_be_bytes());
    for (report, out) in reports.iter().zip(output[8..].chunks_exact_mut(24)) {
        report.encode(out)?;
    }
    Ok(length)
}
fn word(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}
