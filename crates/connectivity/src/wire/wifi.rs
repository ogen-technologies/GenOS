//! IEEE 802.11 information elements, RSN advertisements and EAPOL framing.
//! Cipher/AKM selectors remain exact; unknown suites are never treated as open
//! networks or downgraded to a supported authentication mode.
use crate::Failure;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InformationElement<'a> {
    pub id: u8,
    pub data: &'a [u8],
}
pub struct InformationElements<'a> {
    bytes: &'a [u8],
    offset: usize,
}
impl<'a> InformationElements<'a> {
    pub fn new(bytes: &'a [u8]) -> Result<Self, Failure> {
        if bytes.len() > 4096 {
            return Err(Failure::Capacity);
        }
        Ok(Self { bytes, offset: 0 })
    }
}
impl<'a> Iterator for InformationElements<'a> {
    type Item = Result<InformationElement<'a>, Failure>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.offset >= self.bytes.len() {
            return None;
        }
        let at = self.offset;
        if self.bytes.len() - at < 2 {
            self.offset = self.bytes.len();
            return Some(Err(Failure::Invalid));
        }
        let end = at + 2 + usize::from(self.bytes[at + 1]);
        if end > self.bytes.len() {
            self.offset = self.bytes.len();
            return Some(Err(Failure::Invalid));
        }
        self.offset = end;
        Some(Ok(InformationElement {
            id: self.bytes[at],
            data: &self.bytes[at + 2..end],
        }))
    }
}

pub const MAX_SUITES: usize = 8;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Suite(pub [u8; 4]);
impl Suite {
    pub const CCMP128: Self = Self([0, 15, 172, 4]);
    pub const PSK: Self = Self([0, 15, 172, 2]);
    pub const SAE: Self = Self([0, 15, 172, 8]);
    pub const EAP: Self = Self([0, 15, 172, 1]);
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rsn {
    pub group_cipher: Suite,
    pub pairwise: [Option<Suite>; MAX_SUITES],
    pub authentication: [Option<Suite>; MAX_SUITES],
    pub capabilities: u16,
    pub pmkid_count: u16,
    pub management_cipher: Option<Suite>,
}
impl Rsn {
    pub fn decode(bytes: &[u8]) -> Result<Self, Failure> {
        let mut reader = Reader { bytes, at: 0 };
        if reader.u16()? != 1 {
            return Err(Failure::Unsupported);
        }
        let group_cipher = reader.suite()?;
        let pairwise = reader.suites()?;
        let authentication = reader.suites()?;
        let capabilities = if reader.remaining() != 0 {
            reader.u16()?
        } else {
            0
        };
        let pmkid_count = if reader.remaining() != 0 {
            reader.u16()?
        } else {
            0
        };
        let pmkid_bytes = usize::from(pmkid_count)
            .checked_mul(16)
            .ok_or(Failure::Invalid)?;
        reader.take(pmkid_bytes)?;
        let management_cipher = if reader.remaining() != 0 {
            Some(reader.suite()?)
        } else {
            None
        };
        if reader.remaining() != 0 || capabilities & (1 << 6) != 0 && capabilities & (1 << 7) == 0 {
            return Err(Failure::Invalid);
        }
        Ok(Self {
            group_cipher,
            pairwise,
            authentication,
            capabilities,
            pmkid_count,
            management_cipher,
        })
    }
    pub const fn management_protection_required(self) -> bool {
        self.capabilities & (1 << 6) != 0
    }
    pub const fn management_protection_capable(self) -> bool {
        self.capabilities & (1 << 7) != 0
    }
}
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn remaining(&self) -> usize {
        self.bytes.len() - self.at
    }
    fn take(&mut self, count: usize) -> Result<&'a [u8], Failure> {
        let end = self
            .at
            .checked_add(count)
            .filter(|end| *end <= self.bytes.len())
            .ok_or(Failure::Invalid)?;
        let result = &self.bytes[self.at..end];
        self.at = end;
        Ok(result)
    }
    fn u16(&mut self) -> Result<u16, Failure> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn suite(&mut self) -> Result<Suite, Failure> {
        Ok(Suite(
            self.take(4)?.try_into().map_err(|_| Failure::Invalid)?,
        ))
    }
    fn suites(&mut self) -> Result<[Option<Suite>; MAX_SUITES], Failure> {
        let count = usize::from(self.u16()?);
        if count == 0 || count > MAX_SUITES {
            return Err(Failure::Capacity);
        }
        let mut suites = [None; MAX_SUITES];
        for slot in &mut suites[..count] {
            *slot = Some(self.suite()?);
        }
        Ok(suites)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Eapol<'a> {
    pub version: u8,
    pub packet_type: u8,
    pub body: &'a [u8],
}
impl<'a> Eapol<'a> {
    pub fn decode(bytes: &'a [u8]) -> Result<Self, Failure> {
        if bytes.len() < 4 || !(1..=3).contains(&bytes[0]) {
            return Err(Failure::Invalid);
        }
        let length = usize::from(u16::from_be_bytes([bytes[2], bytes[3]]));
        if length > 4096 || bytes.len() != length + 4 {
            return Err(Failure::Invalid);
        }
        if bytes[1] > 4 {
            return Err(Failure::Unsupported);
        }
        if matches!(bytes[1], 1 | 2) && length != 0 {
            return Err(Failure::Invalid);
        }
        Ok(Self {
            version: bytes[0],
            packet_type: bytes[1],
            body: &bytes[4..],
        })
    }
    pub fn rsn_key(self) -> Result<EapolKey<'a>, Failure> {
        let b = self.body;
        if self.packet_type != 3 || b.len() < 95 || b[0] != 2 {
            return Err(Failure::Invalid);
        }
        let length = usize::from(u16::from_be_bytes([b[93], b[94]]));
        if b.len() != 95 + length {
            return Err(Failure::Invalid);
        }
        Ok(EapolKey {
            information: u16::from_be_bytes([b[1], b[2]]),
            key_length: u16::from_be_bytes([b[3], b[4]]),
            replay_counter: u64::from_be_bytes(b[5..13].try_into().map_err(|_| Failure::Invalid)?),
            nonce: b[13..45].try_into().map_err(|_| Failure::Invalid)?,
            mic: b[77..93].try_into().map_err(|_| Failure::Invalid)?,
            key_data: &b[95..],
        })
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EapolKey<'a> {
    pub information: u16,
    pub key_length: u16,
    pub replay_counter: u64,
    pub nonce: &'a [u8; 32],
    pub mic: &'a [u8; 16],
    pub key_data: &'a [u8],
}
