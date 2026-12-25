//! Explicit PCM transfer contracts. These bytes grant no capture permission,
//! device availability or right to execute an inferred command.
use crate::{Error, OUTPUT_BYTES};
pub const SAMPLE_RATE: u32 = 16000;
pub const MAX_SAMPLES: usize = 30 * SAMPLE_RATE as usize;
pub const PCM_BYTES: usize = MAX_SAMPLES * 2;
pub const HEADER_BYTES: usize = 16;
pub struct Pcm<'a> {
    bytes: &'a [u8],
}
impl<'a> Pcm<'a> {
    pub fn new(bytes: &'a [u8]) -> Result<Self, Error> {
        if bytes.is_empty() || bytes.len() > PCM_BYTES || !bytes.len().is_multiple_of(2) {
            return Err(Error::Limit);
        }
        Ok(Self { bytes })
    }
    pub fn bytes(&self) -> &'a [u8] {
        self.bytes
    }
    pub fn header(&self) -> [u8; HEADER_BYTES] {
        let mut out = [0; HEADER_BYTES];
        out[..4].copy_from_slice(b"OGAQ");
        out[4..8].copy_from_slice(&1u32.to_le_bytes());
        out[8..12].copy_from_slice(&((self.bytes.len() / 2) as u32).to_le_bytes());
        out[12..16].copy_from_slice(&SAMPLE_RATE.to_le_bytes());
        out
    }
    pub fn parse(wire: &'a [u8]) -> Result<Self, Error> {
        if wire.len() < HEADER_BYTES || &wire[..8] != b"OGAQ\x01\0\0\0" {
            return Err(Error::Invalid);
        }
        let count =
            u32::from_le_bytes(wire[8..12].try_into().map_err(|_| Error::Invalid)?) as usize;
        let rate = u32::from_le_bytes(wire[12..16].try_into().map_err(|_| Error::Invalid)?);
        if rate != SAMPLE_RATE || count > MAX_SAMPLES || count * 2 != wire.len() - HEADER_BYTES {
            return Err(Error::Limit);
        }
        Self::new(&wire[HEADER_BYTES..])
    }
}
/// A transcription is untrusted text, never a command or authorization token.
pub fn transcription(wire: &[u8]) -> Result<&str, Error> {
    if wire.len() < HEADER_BYTES
        || wire.len() > HEADER_BYTES + OUTPUT_BYTES
        || &wire[..8] != b"OGAS\x01\0\0\0"
        || u32::from_le_bytes(wire[8..12].try_into().map_err(|_| Error::Invalid)?) != 0
        || u32::from_le_bytes(wire[12..16].try_into().map_err(|_| Error::Invalid)?) as usize
            != wire.len() - HEADER_BYTES
    {
        return Err(Error::Invalid);
    }
    core::str::from_utf8(&wire[HEADER_BYTES..]).map_err(|_| Error::Invalid)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_pcm_rejects_other_rates_truncations_and_unbounded_duration() {
        let pcm = [0; 640];
        let data = Pcm::new(&pcm).unwrap();
        let h = data.header();
        let mut wire = [0; 656];
        wire[..16].copy_from_slice(&h);
        wire[16..].copy_from_slice(data.bytes());
        assert_eq!(Pcm::parse(&wire).unwrap().bytes(), &pcm);
        for cut in 0..wire.len() {
            assert!(Pcm::parse(&wire[..cut]).is_err());
        }
        wire[12..16].copy_from_slice(&48000u32.to_le_bytes());
        assert!(Pcm::parse(&wire).is_err());
        assert!(Pcm::new(&[0]).is_err());
    }
    #[test]
    fn output_is_bounded_utf8_not_authority() {
        let mut v = [0; 18];
        v[..8].copy_from_slice(b"OGAS\x01\0\0\0");
        v[12..16].copy_from_slice(&2u32.to_le_bytes());
        v[16..].copy_from_slice(b"hi");
        assert_eq!(transcription(&v), Ok("hi"));
        v[8] = 1;
        assert!(transcription(&v).is_err());
        v[8] = 0;
        v[16] = 255;
        assert!(transcription(&v).is_err());
    }
}
