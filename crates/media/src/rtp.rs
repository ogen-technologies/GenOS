//! RTP v2 framing, RFC 3550 section 5.1. No codec or authentication assumptions.

use crate::Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Header {
    pub marker: bool,
    pub payload_type: u8,
    pub sequence: u16,
    pub timestamp: u32,
    pub ssrc: u32,
}
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Extension<'a> {
    pub profile: u16,
    pub data: &'a [u8],
}
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Packet<'a> {
    pub header: Header,
    csrc: &'a [u8],
    pub extension: Option<Extension<'a>>,
    pub payload: &'a [u8],
}
impl<'a> Packet<'a> {
    pub fn parse(input: &'a [u8]) -> Result<Self, Error> {
        if input.len() < 12 {
            return Err(Error::Truncated);
        }
        if input[0] >> 6 != 2 {
            return Err(Error::Version);
        }
        let csrc_end = 12 + usize::from(input[0] & 0x0f) * 4;
        let csrc = input.get(12..csrc_end).ok_or(Error::Truncated)?;
        let mut payload_start = csrc_end;
        let extension = if input[0] & 0x10 != 0 {
            let head = input.get(csrc_end..csrc_end + 4).ok_or(Error::Truncated)?;
            let words = usize::from(u16::from_be_bytes([head[2], head[3]]));
            let end = csrc_end.checked_add(4 + words * 4).ok_or(Error::Capacity)?;
            let data = input.get(csrc_end + 4..end).ok_or(Error::Truncated)?;
            payload_start = end;
            Some(Extension {
                profile: u16::from_be_bytes([head[0], head[1]]),
                data,
            })
        } else {
            None
        };
        let mut payload_end = input.len();
        if input[0] & 0x20 != 0 {
            let padding = usize::from(*input.last().ok_or(Error::Truncated)?);
            if padding == 0 || padding > input.len() - payload_start {
                return Err(Error::Syntax);
            }
            payload_end -= padding;
        }
        Ok(Self {
            header: Header {
                marker: input[1] & 0x80 != 0,
                payload_type: input[1] & 0x7f,
                sequence: u16::from_be_bytes([input[2], input[3]]),
                timestamp: u32::from_be_bytes([input[4], input[5], input[6], input[7]]),
                ssrc: u32::from_be_bytes([input[8], input[9], input[10], input[11]]),
            },
            csrc,
            extension,
            payload: &input[payload_start..payload_end],
        })
    }
    pub fn csrc(&self) -> impl Iterator<Item = u32> + '_ {
        self.csrc
            .chunks_exact(4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
}

pub fn encode(
    header: Header,
    csrc: &[u32],
    extension: Option<Extension<'_>>,
    payload: &[u8],
    output: &mut [u8],
) -> Result<usize, Error> {
    if header.payload_type > 127 || csrc.len() > 15 {
        return Err(Error::Syntax);
    }
    let extension_len = if let Some(extension) = extension {
        if extension.data.len() % 4 != 0 || extension.data.len() / 4 > usize::from(u16::MAX) {
            return Err(Error::Syntax);
        }
        extension.data.len() + 4
    } else {
        0
    };
    let header_len = 12 + csrc.len() * 4 + extension_len;
    let len = header_len
        .checked_add(payload.len())
        .ok_or(Error::Capacity)?;
    let out = output.get_mut(..len).ok_or(Error::Capacity)?;
    out[0] = 0x80 | csrc.len() as u8 | if extension.is_some() { 0x10 } else { 0 };
    out[1] = header.payload_type | if header.marker { 0x80 } else { 0 };
    out[2..4].copy_from_slice(&header.sequence.to_be_bytes());
    out[4..8].copy_from_slice(&header.timestamp.to_be_bytes());
    out[8..12].copy_from_slice(&header.ssrc.to_be_bytes());
    let mut at = 12;
    for csrc in csrc {
        out[at..at + 4].copy_from_slice(&csrc.to_be_bytes());
        at += 4;
    }
    if let Some(extension) = extension {
        out[at..at + 2].copy_from_slice(&extension.profile.to_be_bytes());
        out[at + 2..at + 4].copy_from_slice(&((extension.data.len() / 4) as u16).to_be_bytes());
        out[at + 4..at + extension_len].copy_from_slice(extension.data);
    }
    out[header_len..].copy_from_slice(payload);
    Ok(len)
}
