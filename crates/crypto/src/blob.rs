//! Bounded, independently authenticated XGF3 segments for file services.
//!
//! The file owner authenticates an ordered manifest of these segments and
//! publishes it only after finalization. A segment authenticates its complete
//! plaintext before it is returned. There is no bare, unauthenticated range API.
use crate::LocalVault;
use alloc::vec::Vec;
use gen_app_contract::AppError;
use gen_cypher::{FileCipher, FileOptions, io::Cursor};
use zeroize::Zeroizing;

pub const SEGMENT_BYTES: usize = 8192;
pub const CHUNK_BYTES: usize = 2048;
pub const ENVELOPE_BYTES: usize = 32768;
const XGF_HEADER: usize = 64;
const RECORD_HEADER: usize = 13;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SegmentContext {
    pub scope: [u8; 32],
    pub blob: [u8; 32],
    pub revision: u64,
    pub index: u32,
    pub plaintext_length: u32,
}
impl SegmentContext {
    fn validate(self) -> Result<(), AppError> {
        if self.revision == 0 || self.plaintext_length as usize > SEGMENT_BYTES {
            Err(AppError::Capacity)
        } else {
            Ok(())
        }
    }
}

/// Validate all framing lengths against the actual bounded input *before*
/// FileCipher can allocate from a hostile length word. Cryptographic validation
/// remains entirely in Gen-Cypher; this is an allocation admission layer.
pub fn validate_envelope(bytes: &[u8], plaintext_length: usize) -> Result<(), AppError> {
    if bytes.len() > ENVELOPE_BYTES
        || plaintext_length > SEGMENT_BYTES
        || bytes.get(..4) != Some(b"XGF3")
    {
        return Err(AppError::Invalid);
    }
    let size = bytes
        .get(XGF_HEADER..XGF_HEADER + 4)
        .ok_or(AppError::Invalid)?;
    let manifest = u32::from_be_bytes(size.try_into().map_err(|_| AppError::Invalid)?) as usize;
    if manifest == 0 {
        return Err(AppError::Invalid);
    }
    let mut offset = (XGF_HEADER + 4)
        .checked_add(manifest)
        .ok_or(AppError::Invalid)?;
    if offset > bytes.len() {
        return Err(AppError::Invalid);
    }
    let records = plaintext_length.div_ceil(CHUNK_BYTES).max(1);
    for index in 0..records {
        let stop = offset.checked_add(RECORD_HEADER).ok_or(AppError::Invalid)?;
        let header = bytes.get(offset..stop).ok_or(AppError::Invalid)?;
        let actual = u64::from_be_bytes(header[1..9].try_into().map_err(|_| AppError::Invalid)?);
        let length =
            u32::from_be_bytes(header[9..13].try_into().map_err(|_| AppError::Invalid)?) as usize;
        let last = u8::from(index + 1 == records);
        if header[0] != last || actual != index as u64 || length == 0 {
            return Err(AppError::Invalid);
        }
        offset = stop.checked_add(length).ok_or(AppError::Invalid)?;
        if offset > bytes.len() {
            return Err(AppError::Invalid);
        }
    }
    if offset != bytes.len() {
        return Err(AppError::Invalid);
    }
    Ok(())
}

impl LocalVault {
    /// One bounded unit of a segmented stream; execute outside the frame loop.
    pub fn encrypt_blob_segment(
        &mut self,
        context: SegmentContext,
        clear: &[u8],
    ) -> Result<Vec<u8>, AppError> {
        context.validate()?;
        if clear.len() != context.plaintext_length as usize {
            return Err(AppError::Invalid);
        }
        let cipher = self.scoped_cipher(&context.scope)?;
        let aad = self.blob_aad(context);
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(ENVELOPE_BYTES)
            .map_err(|_| AppError::Capacity)?;
        FileCipher::new(&cipher)
            .encode_v3(
                &mut Cursor::new(clear),
                &mut bytes,
                clear.len() as u64,
                FileOptions {
                    chunk_size: CHUNK_BYTES,
                    aad: Some(&aad),
                    max_output_bytes: ENVELOPE_BYTES as u64,
                    ..FileOptions::default()
                },
            )
            .map_err(|_| AppError::Authentication)?;
        validate_envelope(&bytes, clear.len())?;
        Ok(bytes)
    }
    pub fn decrypt_blob_segment(
        &mut self,
        context: SegmentContext,
        encrypted: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, AppError> {
        context.validate()?;
        validate_envelope(encrypted, context.plaintext_length as usize)?;
        let cipher = self.scoped_cipher(&context.scope)?;
        let aad = self.blob_aad(context);
        let mut clear = Zeroizing::new(Vec::new());
        clear
            .try_reserve_exact(context.plaintext_length as usize)
            .map_err(|_| AppError::Capacity)?;
        let stats = FileCipher::new(&cipher)
            .decode_v3(
                &mut Cursor::new(encrypted),
                &mut *clear,
                FileOptions {
                    chunk_size: CHUNK_BYTES,
                    aad: Some(&aad),
                    max_output_bytes: context.plaintext_length as u64,
                    ..FileOptions::default()
                },
            )
            .map_err(|_| AppError::Authentication)?;
        if stats.output_bytes != context.plaintext_length as u64
            || stats.plaintext_chunk_size != Some(CHUNK_BYTES)
        {
            return Err(AppError::Authentication);
        }
        Ok(clear)
    }
}
