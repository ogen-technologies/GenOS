//! ISO 7816 short APDUs and USIM/ISIM AKA response framing.
//! The SIM retains its permanent key. These buffers are system-service-only.
use crate::{Error, service::SecretDigits};
use zeroize::Zeroize;

pub const MAX_APDU: usize = 261;
pub struct Apdu {
    bytes: [u8; MAX_APDU],
    len: usize,
}
impl Apdu {
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
    pub fn short(
        cla: u8,
        ins: u8,
        p1: u8,
        p2: u8,
        data: &[u8],
        le: Option<u16>,
    ) -> Result<Self, Error> {
        if data.len() > 255 || le.is_some_and(|v| v == 0 || v > 256) {
            return Err(Error::Bounds);
        }
        let mut apdu = Self {
            bytes: [0; MAX_APDU],
            len: 4,
        };
        apdu.bytes[..4].copy_from_slice(&[cla, ins, p1, p2]);
        if !data.is_empty() {
            apdu.bytes[4] = data.len() as u8;
            apdu.bytes[5..5 + data.len()].copy_from_slice(data);
            apdu.len = 5 + data.len();
        }
        if let Some(le) = le {
            apdu.bytes[apdu.len] = if le == 256 { 0 } else { le as u8 };
            apdu.len += 1;
        }
        Ok(apdu)
    }
}
impl core::fmt::Debug for Apdu {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Apdu")
            .field("bytes", &self.len)
            .finish_non_exhaustive()
    }
}
impl Drop for Apdu {
    fn drop(&mut self) {
        self.bytes.zeroize();
        self.len.zeroize();
    }
}
fn class(channel: u8) -> Result<u8, Error> {
    match channel {
        0..=3 => Ok(channel),
        4..=19 => Ok(0x40 | (channel - 4)),
        _ => Err(Error::Invalid),
    }
}
pub fn verify_pin(channel: u8, reference: u8, pin: &SecretDigits) -> Result<Apdu, Error> {
    if !matches!(reference, 1 | 2 | 0x81 | 0x82) {
        return Err(Error::Invalid);
    }
    let mut data = [0xff; 8];
    data[..pin.expose().len()].copy_from_slice(pin.expose());
    let result = Apdu::short(class(channel)?, 0x20, 0, reference, &data, None);
    data.zeroize();
    result
}
pub fn unblock_pin(
    channel: u8,
    reference: u8,
    puk: &SecretDigits,
    pin: &SecretDigits,
) -> Result<Apdu, Error> {
    if puk.expose().len() != 8 || !matches!(reference, 1 | 2 | 0x81 | 0x82) {
        return Err(Error::Invalid);
    }
    let mut data = [0xff; 16];
    data[..8].copy_from_slice(puk.expose());
    data[8..8 + pin.expose().len()].copy_from_slice(pin.expose());
    let result = Apdu::short(class(channel)?, 0x2c, 0, reference, &data, None);
    data.zeroize();
    result
}
pub fn authenticate_aka(channel: u8, rand: &[u8; 16], autn: &[u8; 16]) -> Result<Apdu, Error> {
    let mut data = [0; 34];
    data[0] = 16;
    data[1..17].copy_from_slice(rand);
    data[17] = 16;
    data[18..34].copy_from_slice(autn);
    let result = Apdu::short(class(channel)?, 0x88, 0, 0x81, &data, Some(256));
    data.zeroize();
    result
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Success,
    MoreData(u16),
    WrongLength(u16),
    VerificationFailed { remaining: u8 },
    Blocked,
    AuthenticationFailed,
    Other(u16),
}
pub struct Response<'a> {
    pub data: &'a [u8],
    pub status: Status,
}
pub fn response(bytes: &[u8]) -> Result<Response<'_>, Error> {
    if bytes.len() < 2 || bytes.len() > 258 {
        return Err(Error::Bounds);
    }
    let offset = bytes.len() - 2;
    let sw1 = bytes[offset];
    let sw2 = bytes[offset + 1];
    let status = match (sw1, sw2) {
        (0x90, 0) => Status::Success,
        (0x61, _) => Status::MoreData(if sw2 == 0 { 256 } else { sw2 as u16 }),
        (0x6c, _) => Status::WrongLength(if sw2 == 0 { 256 } else { sw2 as u16 }),
        (0x63, n) if n & 0xf0 == 0xc0 => Status::VerificationFailed { remaining: n & 15 },
        (0x69, 0x83) => Status::Blocked,
        (0x98, 0x62) => Status::AuthenticationFailed,
        _ => Status::Other(u16::from_be_bytes([sw1, sw2])),
    };
    Ok(Response {
        data: &bytes[..offset],
        status,
    })
}
/// Secret-bearing response; access is borrowed and its storage is wiped on drop.
pub enum AkaResult {
    Success(AkaKeys),
    Resynchronize([u8; 14]),
}
pub struct AkaKeys {
    res: [u8; 16],
    res_len: u8,
    ck: [u8; 16],
    ik: [u8; 16],
}
impl AkaKeys {
    pub fn res(&self) -> &[u8] {
        &self.res[..self.res_len as usize]
    }
    pub fn ck(&self) -> &[u8; 16] {
        &self.ck
    }
    pub fn ik(&self) -> &[u8; 16] {
        &self.ik
    }
}
impl core::fmt::Debug for AkaResult {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("AkaResult([redacted])")
    }
}
impl Drop for AkaKeys {
    fn drop(&mut self) {
        self.res.zeroize();
        self.res_len.zeroize();
        self.ck.zeroize();
        self.ik.zeroize();
    }
}
impl Drop for AkaResult {
    fn drop(&mut self) {
        if let Self::Resynchronize(auts) = self {
            auts.zeroize();
        }
    }
}
pub fn decode_aka(bytes: &[u8]) -> Result<AkaResult, Error> {
    let r = response(bytes)?;
    if r.status != Status::Success {
        return Err(Error::Rejected);
    }
    let Some((&tag, data)) = r.data.split_first() else {
        return Err(Error::Invalid);
    };
    if tag == 0xdc {
        if data.len() != 15 || data[0] != 14 {
            return Err(Error::Invalid);
        }
        let mut auts = [0; 14];
        auts.copy_from_slice(&data[1..]);
        return Ok(AkaResult::Resynchronize(auts));
    }
    if tag != 0xdb || data.is_empty() {
        return Err(Error::Invalid);
    }
    let n = data[0] as usize;
    if !(4..=16).contains(&n) {
        return Err(Error::Invalid);
    }
    let ck_len = 1 + n;
    let ck_start = ck_len + 1;
    let ik_len = ck_start + 16;
    let ik_start = ik_len + 1;
    let end = ik_start + 16;
    if data.len() < end || data[ck_len] != 16 || data[ik_len] != 16 {
        return Err(Error::Invalid);
    }
    // USIM may return Kc as the final field. ISIM commonly omits it.
    if data.len() != end && (data.len() != end + 9 || data[end] != 8) {
        return Err(Error::Invalid);
    }
    let mut keys = AkaKeys {
        res: [0; 16],
        res_len: n as u8,
        ck: [0; 16],
        ik: [0; 16],
    };
    keys.res[..n].copy_from_slice(&data[1..1 + n]);
    keys.ck.copy_from_slice(&data[ck_start..ik_len]);
    keys.ik.copy_from_slice(&data[ik_start..end]);
    Ok(AkaResult::Success(keys))
}
