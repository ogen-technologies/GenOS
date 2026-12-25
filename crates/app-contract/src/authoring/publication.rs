//! Fixed publisher-proof transcript. Values are metadata, never a signing grant.
//! Reconstructing the message here prevents an arbitrary JSON signing oracle.
use crate::{AppError, Text};
use core::fmt::{self, Write};
pub const PUBLISHER_PROOF_BYTES: usize = 2048;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublisherProofFields {
    pub account: [u8; 32],
    pub device: [u8; 32],
    pub key_id: [u8; 32],
    pub key_version: u16,
    pub publisher: [u8; 32],
    pub operation: [u8; 32],
    pub challenge: [u8; 32],
    pub nonce: [u8; 32],
    pub audience: Text<253>,
    pub label: Text<64>,
    pub expires: u64,
}
pub struct PublisherProof(PublisherProofFields);
impl PublisherProof {
    pub fn new(fields: PublisherProofFields) -> Result<Self, AppError> {
        Text::<64>::new(fields.label.as_str())?;
        Text::<253>::new(fields.audience.as_str())?;
        if [
            fields.account,
            fields.device,
            fields.key_id,
            fields.publisher,
            fields.operation,
            fields.challenge,
            fields.nonce,
        ]
        .contains(&[0; 32])
            || !(1..=256).contains(&fields.key_version)
            || fields.label.is_empty()
            || fields.expires == 0
            || fields.expires > ((1u64 << 53) - 1)
        {
            return Err(AppError::Invalid);
        }
        let host = fields
            .audience
            .as_str()
            .strip_prefix("https://")
            .ok_or(AppError::Invalid)?;
        if host.is_empty()
            || !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
        {
            return Err(AppError::Invalid);
        }
        Ok(Self(fields))
    }
    pub const fn fields(&self) -> PublisherProofFields {
        self.0
    }
    pub fn encode(&self, output: &mut [u8], now: u64) -> Result<usize, AppError> {
        if self.0.expires <= now || self.0.expires > now.saturating_add(120) {
            return Err(AppError::StaleInstance);
        }
        let f = self.0;
        let mut out = Bounded {
            bytes: output,
            used: 0,
        };
        write!(out,"OGEN-STORE-PUBLISHER-1\n{{\"account\":\"{}\",\"audience\":{},\"challengeId\":\"{}\",\"device\":\"{}\",\"expiresAt\":{},\"keyId\":\"{}\",\"keyVersion\":{},\"label\":{},\"nonce\":\"{}\",\"operationId\":\"{}\",\"publisher\":\"{}\",\"schema\":\"ogen.store.publisher-proof.v1\"}}",Hex(&f.account),Json(f.audience.as_str()),Hex(&f.challenge),Hex(&f.device),f.expires,Hex(&f.key_id),f.key_version,Json(f.label.as_str()),Hex(&f.nonce),Hex(&f.operation),Hex(&f.publisher)).map_err(|_|AppError::Capacity)?;
        Ok(out.used)
    }
}
struct Bounded<'a> {
    bytes: &'a mut [u8],
    used: usize,
}
impl Write for Bounded<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let end = self.used.checked_add(s.len()).ok_or(fmt::Error)?;
        let out = self.bytes.get_mut(self.used..end).ok_or(fmt::Error)?;
        out.copy_from_slice(s.as_bytes());
        self.used = end;
        Ok(())
    }
}
struct Hex<'a>(&'a [u8; 32]);
impl fmt::Display for Hex<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 {
            write!(out, "{b:02x}")?;
        }
        Ok(())
    }
}
struct Json<'a>(&'a str);
impl fmt::Display for Json<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_char('"')?;
        for c in self.0.chars() {
            if matches!(c, '"' | '\\') {
                out.write_char('\\')?;
            }
            out.write_char(c)?;
        }
        out.write_char('"')
    }
}
