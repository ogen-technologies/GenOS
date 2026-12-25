//! Strict port-addressed 8-bit SMS-DELIVER, TS23.040 §9.2.3.24 and
//! TS23.038 §4. Only the WDP push destination2948 is admitted here.
//! Reference: https://www.etsi.org/deliver/etsi_ts/123000_123099/123040/18.00.00_60/ts_123040v180000p.pdf
use super::*;
pub const WAP_PUSH_PORT: u16 = 2948;
pub const MAX_BYTES: usize = 140;
pub struct DeliveredBinary {
    pub origin: Text<32>,
    pub timestamp: Timestamp,
    pub concatenation: Option<Concatenation>,
    pub source_port: u16,
    pub destination_port: u16,
    bytes: [u8; MAX_BYTES],
    length: usize,
}
impl DeliveredBinary {
    pub fn data(&self) -> &[u8] {
        &self.bytes[..self.length]
    }
}
impl core::fmt::Debug for DeliveredBinary {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DeliveredBinary")
            .field("length", &self.length)
            .finish_non_exhaustive()
    }
}
impl Drop for DeliveredBinary {
    fn drop(&mut self) {
        self.bytes.zeroize();
        self.length.zeroize();
    }
}
pub fn decode_wap_deliver(tpdu: &[u8]) -> Result<DeliveredBinary, Error> {
    if tpdu.len() > MAX_TPDU {
        return Err(Error::Bounds);
    }
    let mut c = Cursor {
        bytes: tpdu,
        pos: 0,
    };
    let first = c.byte()?;
    if first & 3 != 0 || first & 0x40 == 0 {
        return Err(Error::Unsupported);
    }
    let origin = decode_address(&mut c)?;
    if c.byte()? != 0 {
        return Err(Error::Unsupported);
    }
    let dcs = c.byte()?;
    // General uncompressed 8-bit DCS, or the F-group 8-bit class form.
    if !((dcs & 0xe0 == 0 && dcs & 0x0c == 0x04) || dcs & 0xfc == 0xf4) {
        return Err(Error::Unsupported);
    }
    let timestamp = timestamp(&mut c)?;
    let n = c.byte()? as usize;
    if n > MAX_BYTES {
        return Err(Error::Bounds);
    }
    let data = c.take(n)?;
    c.end()?;
    let h = data.first().copied().ok_or(Error::Bounds)? as usize + 1;
    if h > n {
        return Err(Error::Bounds);
    }
    let mut p = 1;
    let mut ports = None;
    let mut concatenation = None;
    while p < h {
        let tag = *data.get(p).ok_or(Error::Bounds)?;
        let len = *data.get(p + 1).ok_or(Error::Bounds)? as usize;
        p += 2;
        let end = p
            .checked_add(len)
            .filter(|end| *end <= h)
            .ok_or(Error::Bounds)?;
        let v = &data[p..end];
        match (tag, len) {
            (5, 4) if ports.is_none() => {
                ports = Some((
                    u16::from_be_bytes([v[0], v[1]]),
                    u16::from_be_bytes([v[2], v[3]]),
                ))
            }
            (0, 3) if concatenation.is_none() => {
                concatenation = Some(Concatenation {
                    reference: v[0] as u16,
                    total: v[1],
                    part: v[2],
                    wide: false,
                })
            }
            (8, 4) if concatenation.is_none() => {
                concatenation = Some(Concatenation {
                    reference: u16::from_be_bytes([v[0], v[1]]),
                    total: v[2],
                    part: v[3],
                    wide: true,
                })
            }
            _ => return Err(Error::Unsupported),
        }
        p = end;
    }
    let (destination_port, source_port) = ports.ok_or(Error::Unsupported)?;
    if destination_port != WAP_PUSH_PORT || source_port == 0 {
        return Err(Error::Unsupported);
    }
    if let Some(concat) = concatenation {
        concat.validate()?;
        if concat.total as usize > MAX_PARTS {
            return Err(Error::Bounds);
        }
    }
    if h == n {
        return Err(Error::Invalid);
    }
    let mut message = DeliveredBinary {
        origin,
        timestamp,
        concatenation,
        source_port,
        destination_port,
        bytes: [0; MAX_BYTES],
        length: n - h,
    };
    message.bytes[..n - h].copy_from_slice(&data[h..]);
    Ok(message)
}
