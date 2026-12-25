//! Bluetooth LE advertising data and HCI event framing.
use crate::Failure;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdvertisingField<'a> {
    pub kind: u8,
    pub value: &'a [u8],
}
pub struct AdvertisingData<'a> {
    bytes: &'a [u8],
    offset: usize,
    stopped: bool,
}
impl<'a> AdvertisingData<'a> {
    pub fn new(bytes: &'a [u8]) -> Result<Self, Failure> {
        // Extended advertising can carry up to 1650 bytes, legacy up to 31.
        if bytes.len() > 1650 {
            return Err(Failure::Capacity);
        }
        Ok(Self {
            bytes,
            offset: 0,
            stopped: false,
        })
    }
}
impl<'a> Iterator for AdvertisingData<'a> {
    type Item = Result<AdvertisingField<'a>, Failure>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.stopped || self.offset == self.bytes.len() {
            return None;
        }
        let length = usize::from(self.bytes[self.offset]);
        if length == 0 {
            self.stopped = true;
            return if self.bytes[self.offset..].iter().all(|b| *b == 0) {
                None
            } else {
                Some(Err(Failure::Invalid))
            };
        }
        let start = self.offset + 1;
        let Some(end) = start
            .checked_add(length)
            .filter(|end| *end <= self.bytes.len())
        else {
            self.stopped = true;
            return Some(Err(Failure::Invalid));
        };
        self.offset = end;
        Some(Ok(AdvertisingField {
            kind: self.bytes[start],
            value: &self.bytes[start + 1..end],
        }))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HciEvent<'a> {
    pub code: u8,
    pub parameters: &'a [u8],
}
impl<'a> HciEvent<'a> {
    /// HCI event packet without its transport-specific indicator byte.
    pub fn decode(packet: &'a [u8]) -> Result<Self, Failure> {
        if packet.len() < 2 || packet.len() != usize::from(packet[1]) + 2 {
            return Err(Failure::Invalid);
        }
        Ok(Self {
            code: packet[0],
            parameters: &packet[2..],
        })
    }
    pub fn command_complete(self) -> Result<(u8, u16, &'a [u8]), Failure> {
        if self.code != 0x0e || self.parameters.len() < 3 {
            return Err(Failure::Invalid);
        }
        Ok((
            self.parameters[0],
            u16::from_le_bytes([self.parameters[1], self.parameters[2]]),
            &self.parameters[3..],
        ))
    }
}

pub fn encode_command(opcode: u16, parameters: &[u8], output: &mut [u8]) -> Result<usize, Failure> {
    if opcode == 0 || parameters.len() > 255 || output.len() < parameters.len() + 3 {
        return Err(Failure::Invalid);
    }
    output[..2].copy_from_slice(&opcode.to_le_bytes());
    output[2] = parameters.len() as u8;
    output[3..3 + parameters.len()].copy_from_slice(parameters);
    Ok(parameters.len() + 3)
}
