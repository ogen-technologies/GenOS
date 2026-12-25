//! Separate trusted generation grammar from untrusted prompt/context text.
//! Syntax/authority validation remains the assistant broker's responsibility.
use crate::{Error, INPUT_BYTES};
pub const SCHEMA_BYTES: usize = 32 * 1024;
pub const HEADER_BYTES: usize = 16;
pub const WIRE_BYTES: usize = HEADER_BYTES + INPUT_BYTES + SCHEMA_BYTES;
pub const MAGIC: &[u8; 8] = b"OGIQ0001";
pub struct Request<'a> {
    pub prompt: &'a [u8],
    pub schema: &'a [u8],
}
impl<'a> Request<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        if bytes.len() < HEADER_BYTES || &bytes[..8] != MAGIC {
            return Err(Error::Invalid);
        }
        let prompt =
            u32::from_le_bytes(bytes[8..12].try_into().map_err(|_| Error::Invalid)?) as usize;
        let schema =
            u32::from_le_bytes(bytes[12..16].try_into().map_err(|_| Error::Invalid)?) as usize;
        if prompt == 0
            || prompt > INPUT_BYTES
            || schema == 0
            || schema > SCHEMA_BYTES
            || HEADER_BYTES + prompt + schema != bytes.len()
        {
            return Err(Error::Limit);
        }
        let (prompt, schema) = bytes[HEADER_BYTES..].split_at(prompt);
        if core::str::from_utf8(prompt).is_err() || core::str::from_utf8(schema).is_err() {
            return Err(Error::Invalid);
        }
        Ok(Self { prompt, schema })
    }
}
pub fn encode(out: &mut [u8], prompt: &[u8], schema: &[u8]) -> Result<usize, Error> {
    if prompt.is_empty()
        || prompt.len() > INPUT_BYTES
        || schema.is_empty()
        || schema.len() > SCHEMA_BYTES
    {
        return Err(Error::Limit);
    }
    if core::str::from_utf8(prompt).is_err() || core::str::from_utf8(schema).is_err() {
        return Err(Error::Invalid);
    }
    let len = HEADER_BYTES + prompt.len() + schema.len();
    if out.len() < len {
        return Err(Error::Limit);
    }
    out[..8].copy_from_slice(MAGIC);
    out[8..12].copy_from_slice(&(prompt.len() as u32).to_le_bytes());
    out[12..16].copy_from_slice(&(schema.len() as u32).to_le_bytes());
    out[HEADER_BYTES..HEADER_BYTES + prompt.len()].copy_from_slice(prompt);
    out[HEADER_BYTES + prompt.len()..len].copy_from_slice(schema);
    Ok(len)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_schema_is_separate_and_closed() {
        let mut bytes = [0; 128];
        let n = encode(&mut bytes, b"untrusted goal", b"{\"type\":\"object\"}").unwrap();
        let request = Request::parse(&bytes[..n]).unwrap();
        assert_eq!(request.prompt, b"untrusted goal");
        assert_eq!(request.schema, b"{\"type\":\"object\"}");
        for cut in 0..n {
            assert!(Request::parse(&bytes[..cut]).is_err());
        }
        assert!(Request::parse(&bytes[..n + 1]).is_err());
        bytes[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Request::parse(&bytes[..n]).is_err());
        assert!(encode(&mut bytes, b"ok", b"\xff").is_err());
    }
}
