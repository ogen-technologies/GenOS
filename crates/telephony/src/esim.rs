//! Consumer eSIM codecs and durable ES9+/ES10 service owners. Authentication
//! is performed by verified TLS and the selected eUICC; profile state is never
//! inferred from an HTTP 200 or an APDU status word alone.
use crate::{Error, Text};

pub mod download;
pub mod es10;
pub mod es9;
pub mod lpa;
pub mod maintenance;
#[cfg(feature = "network")]
pub mod network;
pub mod service;

pub struct ActivationCode {
    host: Text<253>,
    matching_id: Text<256>,
}
impl ActivationCode {
    /// Accept the base SGP.22 format; optional extensions must be implemented
    /// explicitly instead of silently discarding their security semantics.
    pub fn parse(input: &str) -> Result<Self, Error> {
        let input = input.strip_prefix("LPA:").unwrap_or(input);
        let mut fields = input.split('$');
        if fields.next() != Some("1") {
            return Err(Error::Unsupported);
        }
        let host = fields.next().ok_or(Error::Invalid)?;
        let matching_id = fields.next().ok_or(Error::Invalid)?;
        if fields.next().is_some() {
            return Err(Error::Unsupported);
        }
        if host.is_empty()
            || host.len() > 253
            || host.ends_with('.')
            || host.split('.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            return Err(Error::Invalid);
        }
        if matching_id.is_empty()
            || matching_id.len() > 256
            || !matching_id
                .bytes()
                .all(|b| (0x21..=0x7e).contains(&b) && !matches!(b, b'$' | b'"' | b'\\'))
        {
            return Err(Error::Invalid);
        }
        Ok(Self {
            host: Text::new(host)?,
            matching_id: Text::new(matching_id)?,
        })
    }
    pub fn server(&self) -> &str {
        self.host.as_str()
    }
    pub fn matching_id(&self) -> &str {
        self.matching_id.as_str()
    }
}
impl core::fmt::Debug for ActivationCode {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("ActivationCode([redacted])")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Tlv<'a> {
    pub tag: u32,
    pub value: &'a [u8],
}
pub struct TlvReader<'a> {
    bytes: &'a [u8],
    pos: usize,
    remaining: u16,
    failed: bool,
}
impl<'a> TlvReader<'a> {
    pub fn new(bytes: &'a [u8], max_bytes: usize, max_elements: u16) -> Result<Self, Error> {
        if bytes.len() > max_bytes || max_elements == 0 {
            return Err(Error::Bounds);
        }
        Ok(Self {
            bytes,
            pos: 0,
            remaining: max_elements,
            failed: false,
        })
    }
    pub fn read(&mut self) -> Result<Option<Tlv<'a>>, Error> {
        if self.failed {
            return Err(Error::Invalid);
        }
        if self.pos == self.bytes.len() {
            return Ok(None);
        }
        let result = self.read_one();
        if result.is_err() {
            self.failed = true;
        }
        result.map(Some)
    }
    fn byte(&mut self) -> Result<u8, Error> {
        let b = *self.bytes.get(self.pos).ok_or(Error::Bounds)?;
        self.pos += 1;
        Ok(b)
    }
    fn read_one(&mut self) -> Result<Tlv<'a>, Error> {
        let (tag, length) = self.read_header()?;
        let end = self.pos.checked_add(length).ok_or(Error::Bounds)?;
        let value = self.bytes.get(self.pos..end).ok_or(Error::Bounds)?;
        self.pos = end;
        Ok(Tlv { tag, value })
    }
    fn read_header(&mut self) -> Result<(u32, usize), Error> {
        if self.remaining == 0 {
            return Err(Error::Bounds);
        }
        self.remaining -= 1;
        let first = self.byte()?;
        if matches!(first, 0 | 0xff) {
            return Err(Error::Invalid);
        }
        let mut tag = first as u32;
        if first & 31 == 31 {
            let second = self.byte()?;
            if second & 0x7f == 0 {
                return Err(Error::Invalid);
            }
            tag = (tag << 8) | second as u32;
            if second & 0x80 != 0 {
                let third = self.byte()?;
                if third & 0x80 != 0 {
                    return Err(Error::Bounds);
                }
                tag = (tag << 8) | third as u32;
            } else if second < 31 {
                return Err(Error::Invalid);
            }
        }
        let lead = self.byte()?;
        let length = if lead < 128 {
            lead as usize
        } else {
            let n = (lead & 0x7f) as usize;
            if n == 0 || n > 3 {
                return Err(Error::Bounds);
            }
            let mut size = 0usize;
            for i in 0..n {
                let byte = self.byte()?;
                if i == 0 && byte == 0 {
                    return Err(Error::Invalid);
                }
                size = (size << 8) | byte as usize;
            }
            if size < 128 {
                return Err(Error::Invalid);
            }
            size
        };
        Ok((tag, length))
    }
}
