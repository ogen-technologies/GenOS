//! Bounded EL0 requests. Acceptance means queued, never connected or delivered.
//! There is no caller identity, subscription privilege, or emergency bypass in
//! this wire format. The supervisor chooses and validates all authority.
use crate::{AppError, Text};

pub const WIRE_BYTES: usize = 256;
const MAGIC: &[u8; 4] = b"OGT\x01";
const INTENT_MAGIC: &[u8; 4] = b"OGT\x02";
const STATUS_MAGIC: &[u8; 4] = b"OGI\x01";
pub const INTENT_BYTES: usize = 16;
pub const STATUS_BYTES: usize = 48;

/// Opaque service-issued identity of one explicit user action. Possession is
/// not authority: the supervisor binds it to the authenticated caller/scope.
/// Repeating an intent queries/reconciles it, never creates another emission.
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub struct IntentId([u8; INTENT_BYTES]);
impl IntentId {
    pub fn from_bytes(bytes: [u8; INTENT_BYTES]) -> Result<Self, AppError> {
        if bytes == [0; INTENT_BYTES] {
            Err(AppError::Invalid)
        } else {
            Ok(Self(bytes))
        }
    }
    pub const fn to_bytes(self) -> [u8; INTENT_BYTES] {
        self.0
    }
}
impl core::fmt::Debug for IntentId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("IntentId(..)")
    }
}

/// Version 2 adds an intent identity while retaining the 256-byte ABI bound.
pub struct Envelope {
    pub intent: IntentId,
    pub request: Request,
}
impl Envelope {
    pub fn encode(&self, out: &mut [u8]) -> Result<usize, AppError> {
        Self::encode_request(self.intent, &self.request, out)
    }
    pub fn encode_request(
        intent: IntentId,
        request: &Request,
        out: &mut [u8],
    ) -> Result<usize, AppError> {
        let payload = out.get_mut(INTENT_BYTES..).ok_or(AppError::Capacity)?;
        let length = request.encode(payload)? + INTENT_BYTES;
        out[..4].copy_from_slice(INTENT_MAGIC);
        out[4..4 + INTENT_BYTES].copy_from_slice(&intent.0);
        Ok(length)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        if !(7 + INTENT_BYTES..=WIRE_BYTES).contains(&bytes.len())
            || bytes.get(..4) != Some(INTENT_MAGIC)
        {
            return Err(AppError::Invalid);
        }
        let intent = IntentId::from_bytes(
            bytes[4..4 + INTENT_BYTES]
                .try_into()
                .map_err(|_| AppError::Invalid)?,
        )?;
        let request = Request::decode_payload(&bytes[4 + INTENT_BYTES..])?;
        Ok(Self { intent, request })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum IntentPhase {
    Queued = 0,
    Intent = 1,
    InFlight = 2,
    Submitted = 3,
    Delivered = 4,
    Failed = 5,
    Unknown = 6,
    Ringing = 7,
    Active = 8,
    Ended = 9,
    Missed = 10,
}
/// Authorized projection, not a capability to read the private journal.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct IntentStatus {
    pub phase: IntentPhase,
    pub journal: Option<[u8; 40]>,
}
impl IntentStatus {
    pub fn encode(self, out: &mut [u8]) -> Result<usize, AppError> {
        if out.len() < STATUS_BYTES {
            return Err(AppError::Capacity);
        }
        if self.journal.is_some_and(|id| !valid_journal(&id)) {
            return Err(AppError::Invalid);
        }
        out[..STATUS_BYTES].fill(0);
        out[..4].copy_from_slice(STATUS_MAGIC);
        out[4] = self.phase as u8;
        if let Some(id) = self.journal {
            out[5] = 1;
            out[8..STATUS_BYTES].copy_from_slice(&id);
        }
        Ok(STATUS_BYTES)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.len() != STATUS_BYTES
            || bytes.get(..4) != Some(STATUS_MAGIC)
            || bytes[6..8] != [0; 2]
        {
            return Err(AppError::Invalid);
        }
        let phase = match bytes[4] {
            0 => IntentPhase::Queued,
            1 => IntentPhase::Intent,
            2 => IntentPhase::InFlight,
            3 => IntentPhase::Submitted,
            4 => IntentPhase::Delivered,
            5 => IntentPhase::Failed,
            6 => IntentPhase::Unknown,
            7 => IntentPhase::Ringing,
            8 => IntentPhase::Active,
            9 => IntentPhase::Ended,
            10 => IntentPhase::Missed,
            _ => return Err(AppError::Invalid),
        };
        let journal = match bytes[5] {
            0 if bytes[8..].iter().all(|b| *b == 0) => None,
            1 => {
                let id: [u8; 40] = bytes[8..].try_into().map_err(|_| AppError::Invalid)?;
                if !valid_journal(&id) {
                    return Err(AppError::Invalid);
                }
                Some(id)
            }
            _ => return Err(AppError::Invalid),
        };
        Ok(Self { phase, journal })
    }
}
fn valid_journal(id: &[u8; 40]) -> bool {
    id[..32].iter().any(|b| *b != 0) && id[32..].iter().any(|b| *b != 0)
}

/// Owns private data and erases it on drop. Deliberately not Copy/Clone/Debug.
pub enum Request {
    Dial { number: Text<64> },
    Sms { number: Text<64>, text: Text<160> },
}
impl Drop for Request {
    fn drop(&mut self) {
        match self {
            Self::Dial { number } => number.clear(),
            Self::Sms { number, text } => {
                number.clear();
                text.clear();
            }
        }
    }
}
impl Request {
    pub fn validate(&self) -> Result<(), AppError> {
        let number = match self {
            Self::Dial { number } | Self::Sms { number, .. } => number,
        };
        let bytes = number.as_str().as_bytes();
        if bytes.is_empty()
            || !bytes.iter().enumerate().all(|(i, b)| {
                b.is_ascii_digit() || *b == b'*' || *b == b'#' || (*b == b'+' && i == 0)
            })
            || !bytes.iter().any(u8::is_ascii_digit)
        {
            return Err(AppError::Invalid);
        }
        if let Self::Sms { text, .. } = self {
            if text.is_empty() {
                return Err(AppError::Invalid);
            }
            let mut validated = Text::<160>::new(text.as_str())?;
            validated.clear();
        }
        Ok(())
    }
    pub fn encode(&self, out: &mut [u8]) -> Result<usize, AppError> {
        self.validate()?;
        let (tag, number, text) = match self {
            Self::Dial { number } => (1, number.as_str().as_bytes(), &[][..]),
            Self::Sms { number, text } => (2, number.as_str().as_bytes(), text.as_str().as_bytes()),
        };
        let length = 7 + number.len() + text.len();
        if length > WIRE_BYTES || out.len() < length {
            return Err(AppError::Capacity);
        }
        out[..4].copy_from_slice(MAGIC);
        out[4] = tag;
        out[5] = number.len() as u8;
        out[6] = text.len() as u8;
        out[7..7 + number.len()].copy_from_slice(number);
        out[7 + number.len()..length].copy_from_slice(text);
        Ok(length)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, AppError> {
        if !(7..=WIRE_BYTES).contains(&bytes.len()) || bytes.get(..4) != Some(MAGIC) {
            return Err(AppError::Invalid);
        }
        Self::decode_payload(&bytes[4..])
    }
    fn decode_payload(bytes: &[u8]) -> Result<Self, AppError> {
        if bytes.len() < 3 {
            return Err(AppError::Invalid);
        }
        let (number_len, text_len) = (usize::from(bytes[1]), usize::from(bytes[2]));
        if number_len > 64 || text_len > 160 || bytes.len() != 3 + number_len + text_len {
            return Err(AppError::Invalid);
        }
        let mut number = Text::new(
            core::str::from_utf8(&bytes[3..3 + number_len]).map_err(|_| AppError::Invalid)?,
        )?;
        let result = (|| {
            let request = match bytes[0] {
                1 if text_len == 0 => Self::Dial { number },
                2 => Self::Sms {
                    number,
                    text: Text::new(
                        core::str::from_utf8(&bytes[3 + number_len..])
                            .map_err(|_| AppError::Invalid)?,
                    )?,
                },
                _ => return Err(AppError::Invalid),
            };
            request.validate()?;
            Ok(request)
        })();
        number.clear();
        result
    }
}
