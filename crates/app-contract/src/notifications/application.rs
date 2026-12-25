//! Strict, allocation-free notification command wire format (OGNP/1).
use crate::{AppError, Text};
pub const WIRE_BYTES: usize = 250;
// Registered publication adds one u64 to the existing payload (264 bytes on
// 64-bit); boxing would allocate on the SVC admission path.
#[allow(clippy::large_enum_variant)]
#[derive(Eq, PartialEq)]
pub enum Command {
    Subscribe {
        channel: u16,
        enabled: bool,
    },
    Publish {
        channel: u16,
        sequence: u64,
        title: Text<64>,
        body: Text<160>,
    },
    Register {
        channel: u16,
        label: Text<48>,
    },
    PublishRegistered {
        channel: u16,
        generation: u64,
        sequence: u64,
        title: Text<64>,
        body: Text<160>,
    },
    Status {
        ticket: u64,
    },
}
impl Drop for Command {
    fn drop(&mut self) {
        match self {
            Self::Publish { title, body, .. } | Self::PublishRegistered { title, body, .. } => {
                title.clear();
                body.clear();
            }
            Self::Register { label, .. } => label.clear(),
            _ => {}
        }
    }
}
impl Command {
    pub fn channel(&self) -> u16 {
        match self {
            Self::Subscribe { channel, .. }
            | Self::Publish { channel, .. }
            | Self::Register { channel, .. }
            | Self::PublishRegistered { channel, .. } => *channel,
            Self::Status { .. } => 0,
        }
    }
    pub fn encode(&self, out: &mut [u8]) -> Result<usize, AppError> {
        if self.channel() == 0 && !matches!(self, Self::Status { ticket } if *ticket != 0) {
            return Err(AppError::Invalid);
        }
        let n = match self {
            Self::Subscribe { .. } => 9,
            Self::Publish {
                title,
                body,
                sequence,
                ..
            } => {
                if *sequence == 0 || title.is_empty() {
                    return Err(AppError::Invalid);
                }
                18 + title.as_str().len() + body.as_str().len()
            }
            Self::Register { label, .. } => {
                if label.is_empty() {
                    return Err(AppError::Invalid);
                }
                9 + label.as_str().len()
            }
            Self::PublishRegistered {
                generation,
                sequence,
                title,
                body,
                ..
            } => {
                if *generation == 0
                    || *generation > super::management::MAX_GENERATION
                    || *sequence == 0
                    || title.is_empty()
                {
                    return Err(AppError::Invalid);
                }
                26 + title.as_str().len() + body.as_str().len()
            }
            Self::Status { .. } => 16,
        };
        let out = out.get_mut(..n).ok_or(AppError::Capacity)?;
        out.fill(0);
        out[..5].copy_from_slice(b"OGNP\x01");
        out[6..8].copy_from_slice(&self.channel().to_le_bytes());
        match self {
            Self::Subscribe { enabled, .. } => {
                out[5] = 1;
                out[8] = u8::from(*enabled);
            }
            Self::Publish {
                sequence,
                title,
                body,
                ..
            } => {
                out[5] = 2;
                out[8..16].copy_from_slice(&sequence.to_le_bytes());
                out[16] = title.as_str().len() as u8;
                out[17] = body.as_str().len() as u8;
                let split = 18 + title.as_str().len();
                out[18..split].copy_from_slice(title.as_str().as_bytes());
                out[split..].copy_from_slice(body.as_str().as_bytes());
            }
            Self::Register { label, .. } => {
                out[4] = 2;
                out[5] = 3;
                out[8] = label.as_str().len() as u8;
                out[9..].copy_from_slice(label.as_str().as_bytes());
            }
            Self::PublishRegistered {
                generation,
                sequence,
                title,
                body,
                ..
            } => {
                out[4] = 2;
                out[5] = 4;
                out[8..16].copy_from_slice(&generation.to_le_bytes());
                out[16..24].copy_from_slice(&sequence.to_le_bytes());
                out[24] = title.as_str().len() as u8;
                out[25] = body.as_str().len() as u8;
                let split = 26 + title.as_str().len();
                out[26..split].copy_from_slice(title.as_str().as_bytes());
                out[split..].copy_from_slice(body.as_str().as_bytes());
            }
            Self::Status { ticket } => {
                out[4] = 2;
                out[5] = 5;
                out[8..16].copy_from_slice(&ticket.to_le_bytes());
            }
        }
        Ok(n)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.len() < 9
            || bytes.len() > WIRE_BYTES
            || bytes[..4] != *b"OGNP"
            || !matches!(bytes[4], 1 | 2)
        {
            return Err(AppError::Invalid);
        }
        let channel = u16::from_le_bytes([bytes[6], bytes[7]]);
        if bytes[4] == 2 && bytes[5] == 5 && channel == 0 && bytes.len() == 16 {
            let ticket =
                u64::from_le_bytes(bytes[8..16].try_into().map_err(|_| AppError::Invalid)?);
            return if ticket != 0 {
                Ok(Self::Status { ticket })
            } else {
                Err(AppError::Invalid)
            };
        }
        if channel == 0 {
            return Err(AppError::Invalid);
        }
        match bytes[5] {
            1 if bytes.len() == 9 && bytes[8] <= 1 => Ok(Self::Subscribe {
                channel,
                enabled: bytes[8] == 1,
            }),
            2 if bytes.len() >= 18 => {
                let sequence =
                    u64::from_le_bytes(bytes[8..16].try_into().map_err(|_| AppError::Invalid)?);
                let title_n = usize::from(bytes[16]);
                let body_n = usize::from(bytes[17]);
                if sequence == 0
                    || title_n == 0
                    || title_n > 64
                    || body_n > 160
                    || bytes.len() != 18 + title_n + body_n
                {
                    return Err(AppError::Invalid);
                }
                let title = Text::new(
                    core::str::from_utf8(&bytes[18..18 + title_n])
                        .map_err(|_| AppError::Invalid)?,
                )?;
                let body = Text::new(
                    core::str::from_utf8(&bytes[18 + title_n..]).map_err(|_| AppError::Invalid)?,
                )?;
                Ok(Self::Publish {
                    channel,
                    sequence,
                    title,
                    body,
                })
            }
            3 if bytes[4] == 2 && bytes.len() == 9 + usize::from(bytes[8]) && bytes[8] != 0 => {
                Ok(Self::Register {
                    channel,
                    label: Text::new(
                        core::str::from_utf8(&bytes[9..]).map_err(|_| AppError::Invalid)?,
                    )?,
                })
            }
            4 if bytes[4] == 2 && bytes.len() >= 26 => {
                let generation =
                    u64::from_le_bytes(bytes[8..16].try_into().map_err(|_| AppError::Invalid)?);
                let sequence =
                    u64::from_le_bytes(bytes[16..24].try_into().map_err(|_| AppError::Invalid)?);
                let a = usize::from(bytes[24]);
                let b = usize::from(bytes[25]);
                if generation == 0
                    || generation > super::management::MAX_GENERATION
                    || sequence == 0
                    || a == 0
                    || a > 64
                    || b > 160
                    || bytes.len() != 26 + a + b
                {
                    return Err(AppError::Invalid);
                }
                Ok(Self::PublishRegistered {
                    channel,
                    generation,
                    sequence,
                    title: Text::new(
                        core::str::from_utf8(&bytes[26..26 + a]).map_err(|_| AppError::Invalid)?,
                    )?,
                    body: Text::new(
                        core::str::from_utf8(&bytes[26 + a..]).map_err(|_| AppError::Invalid)?,
                    )?,
                })
            }
            _ => Err(AppError::Invalid),
        }
    }
}
