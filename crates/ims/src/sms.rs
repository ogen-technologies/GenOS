//! SMS relay protocol, 3GPP TS 24.011 §7.3/8.2. This is the RPDU carried in
//! application/vnd.3gpp.sms, not a CP envelope or an SMSC-prefixed modem PDU.
use crate::Error;
use zeroize::Zeroize;
pub const MAX_RPDU: usize = 248;
#[derive(Clone)]
pub struct ServiceCentre {
    bytes: [u8; 11],
    len: usize,
}
impl ServiceCentre {
    /// Explicit SMSC number from the UICC/carrier profile, never the recipient.
    pub fn new(number: &str) -> Result<Self, Error> {
        let (ton, digits) = match number.strip_prefix('+') {
            Some(s) => (0x91, s),
            None => (0x81, number),
        };
        if digits.is_empty() || digits.len() > 20 || !digits.bytes().all(|v| v.is_ascii_digit()) {
            return Err(Error::Syntax);
        }
        let mut s = Self {
            bytes: [0; 11],
            len: 1 + digits.len().div_ceil(2),
        };
        s.bytes[0] = ton;
        for (i, p) in digits.as_bytes().chunks(2).enumerate() {
            s.bytes[i + 1] = (p[0] - b'0') | ((p.get(1).map_or(15, |v| v - b'0')) << 4);
        }
        Ok(s)
    }
    fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}
impl Drop for ServiceCentre {
    fn drop(&mut self) {
        self.bytes.zeroize();
        self.len = 0;
    }
}
#[derive(Debug, Eq, PartialEq)]
pub enum Incoming<'a> {
    Data {
        reference: u8,
        originator: &'a [u8],
        tpdu: &'a [u8],
    },
    Ack {
        reference: u8,
        report: Option<&'a [u8]>,
    },
    Error {
        reference: u8,
        cause: u8,
        report: Option<&'a [u8]>,
    },
}
fn lv<'a>(b: &mut &'a [u8]) -> Result<&'a [u8], Error> {
    let n = usize::from(*b.first().ok_or(Error::Incomplete)?);
    let value = b.get(1..1 + n).ok_or(Error::Incomplete)?;
    *b = &b[1 + n..];
    Ok(value)
}
fn address(b: &[u8]) -> Result<(), Error> {
    if !(2..=11).contains(&b.len())
        || b[0] & 0x80 == 0
        || b[0] & 15 != 1
        || !matches!((b[0] >> 4) & 7, 0..=2)
    {
        return Err(Error::Unsupported);
    }
    for (i, v) in b[1..].iter().enumerate() {
        if v & 15 > 9 || v >> 4 > 9 && !(v >> 4 == 15 && i + 2 == b.len()) {
            return Err(Error::Syntax);
        }
    }
    Ok(())
}
fn report<'a>(b: &mut &'a [u8]) -> Result<Option<&'a [u8]>, Error> {
    if b.is_empty() {
        return Ok(None);
    }
    if b[0] != 0x41 {
        return Err(Error::Unsupported);
    }
    *b = &b[1..];
    let data = lv(b)?;
    if data.is_empty() || data.len() > 232 {
        return Err(Error::Syntax);
    }
    Ok(Some(data))
}
pub fn parse(input: &[u8]) -> Result<Incoming<'_>, Error> {
    if input.len() > MAX_RPDU {
        return Err(Error::Capacity);
    }
    if input.len() < 2 {
        return Err(Error::Incomplete);
    }
    let reference = input[1];
    let mut tail = &input[2..];
    let p = match input[0] {
        1 => {
            let originator = lv(&mut tail)?;
            address(originator)?;
            let destination = lv(&mut tail)?;
            if !destination.is_empty() {
                address(destination)?;
            }
            let tpdu = lv(&mut tail)?;
            if tpdu.is_empty() || tpdu.len() > 232 {
                return Err(Error::Syntax);
            }
            Incoming::Data {
                reference,
                originator,
                tpdu,
            }
        }
        3 => Incoming::Ack {
            reference,
            report: report(&mut tail)?,
        },
        5 => {
            let cause = lv(&mut tail)?;
            if !(1..=2).contains(&cause.len()) || cause[0] & 0x80 != 0 {
                return Err(Error::Syntax);
            }
            Incoming::Error {
                reference,
                cause: cause[0],
                report: report(&mut tail)?,
            }
        }
        _ => return Err(Error::Unsupported),
    };
    if !tail.is_empty() {
        return Err(Error::Syntax);
    }
    Ok(p)
}
pub fn submit<'a>(
    reference: u8,
    centre: &ServiceCentre,
    tpdu: &[u8],
    out: &'a mut [u8],
) -> Result<&'a [u8], Error> {
    if tpdu.is_empty() || tpdu.len() > 232 || tpdu[0] & 3 != 1 {
        return Err(Error::Syntax);
    }
    let n = 5 + centre.len + tpdu.len();
    if n > MAX_RPDU {
        return Err(Error::Capacity);
    }
    let b = out.get_mut(..n).ok_or(Error::Capacity)?;
    b[0] = 0;
    b[1] = reference;
    b[2] = 0;
    b[3] = centre.len as u8;
    b[4..4 + centre.len].copy_from_slice(centre.bytes());
    b[4 + centre.len] = tpdu.len() as u8;
    b[5 + centre.len..].copy_from_slice(tpdu);
    Ok(b)
}
pub fn acknowledge(reference: u8) -> [u8; 2] {
    [2, reference]
}
pub fn reject(reference: u8, cause: u8) -> Result<[u8; 4], Error> {
    if cause > 127 {
        return Err(Error::Syntax);
    }
    Ok([4, reference, 1, cause])
}
