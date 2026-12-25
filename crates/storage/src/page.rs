//! Canonical sorted record pages for paged service collections.
//!
//! This codec is deliberately independent of OGST v1's 512 root objects. The
//! future extent/index owner must store pages below collection roots; allocating
//! one legacy ObjectId per message or chunk is not a scalable collection.
//! Plaintext pages are private service scratch: `Drop` and replacement clear
//! released bytes. Encrypt/authenticate a whole page before persisting it.
use crate::StoreError;
use alloc::{boxed::Box, vec};
use zeroize::Zeroize;

pub const PAGE_BYTES: usize = 8192;
pub const MAX_VALUE_BYTES: usize = 4096;
const HEADER: usize = 32;
const ENTRY_HEADER: usize = 18;
const MAGIC: &[u8; 8] = b"OGRP\x01\0\0\0";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct RecordKey(pub [u8; 16]);

pub struct RecordPage {
    bytes: Box<[u8]>,
}
impl Drop for RecordPage {
    fn drop(&mut self) {
        self.bytes.zeroize();
    }
}

impl RecordPage {
    pub fn empty(revision: u64) -> Result<Self, StoreError> {
        if revision == 0 {
            return Err(StoreError::Corrupt);
        }
        let mut page = Self {
            bytes: vec![0; PAGE_BYTES].into_boxed_slice(),
        };
        page.bytes[..8].copy_from_slice(MAGIC);
        page.bytes[8..16].copy_from_slice(&revision.to_le_bytes());
        page.set_used(HEADER);
        Ok(page)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, StoreError> {
        validate(bytes)?;
        Ok(Self {
            bytes: bytes.into(),
        })
    }
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn revision(&self) -> u64 {
        u64::from_le_bytes(self.bytes[8..16].try_into().expect("validated page"))
    }
    pub fn len(&self) -> usize {
        u16_at(&self.bytes, 16)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn used_bytes(&self) -> usize {
        u16_at(&self.bytes, 18)
    }
    fn set_used(&mut self, value: usize) {
        self.bytes[18..20].copy_from_slice(&(value as u16).to_le_bytes());
    }
    fn set_len(&mut self, value: usize) {
        self.bytes[16..18].copy_from_slice(&(value as u16).to_le_bytes());
    }
    fn locate(&self, key: RecordKey) -> (usize, Option<usize>) {
        let mut offset = HEADER;
        while offset < self.used_bytes() {
            let actual = RecordKey(
                self.bytes[offset..offset + 16]
                    .try_into()
                    .expect("validated key"),
            );
            let length = ENTRY_HEADER + u16_at(&self.bytes, offset + 16);
            if actual >= key {
                return (offset, (actual == key).then_some(length));
            }
            offset += length;
        }
        (offset, None)
    }
    pub fn get(&self, key: RecordKey) -> Option<&[u8]> {
        let (offset, length) = self.locate(key);
        length.map(|length| &self.bytes[offset + ENTRY_HEADER..offset + length])
    }
    /// No allocation. All bounds and space are checked before any mutation.
    pub fn put(&mut self, key: RecordKey, value: &[u8]) -> Result<(), StoreError> {
        if value.len() > MAX_VALUE_BYTES {
            return Err(StoreError::Capacity);
        }
        let (offset, previous) = self.locate(key);
        let old = previous.unwrap_or(0);
        let new = ENTRY_HEADER + value.len();
        let used = self.used_bytes();
        let next = used - old + new;
        if next > PAGE_BYTES {
            return Err(StoreError::Capacity);
        }
        self.bytes.copy_within(offset + old..used, offset + new);
        self.bytes[offset..offset + 16].copy_from_slice(&key.0);
        self.bytes[offset + 16..offset + ENTRY_HEADER]
            .copy_from_slice(&(value.len() as u16).to_le_bytes());
        self.bytes[offset + ENTRY_HEADER..offset + new].copy_from_slice(value);
        if next < used {
            self.bytes[next..used].fill(0);
        }
        if previous.is_none() {
            self.set_len(self.len() + 1);
        }
        self.set_used(next);
        Ok(())
    }
    pub fn remove(&mut self, key: RecordKey) -> bool {
        let (offset, Some(length)) = self.locate(key) else {
            return false;
        };
        let used = self.used_bytes();
        self.bytes.copy_within(offset + length..used, offset);
        self.bytes[used - length..used].fill(0);
        self.set_used(used - length);
        self.set_len(self.len() - 1);
        true
    }
    pub fn iter(&self) -> Records<'_> {
        Records {
            bytes: &self.bytes[..self.used_bytes()],
            offset: HEADER,
        }
    }
    /// Resume by stable last key, not array position. The collection owner also
    /// checks its cursor generation before resolving this page.
    pub fn after(&self, key: RecordKey) -> Records<'_> {
        let (offset, length) = self.locate(key);
        Records {
            bytes: &self.bytes[..self.used_bytes()],
            offset: offset + length.unwrap_or(0),
        }
    }
}

pub struct Records<'a> {
    bytes: &'a [u8],
    offset: usize,
}
impl<'a> Iterator for Records<'a> {
    type Item = (RecordKey, &'a [u8]);
    fn next(&mut self) -> Option<Self::Item> {
        if self.offset == self.bytes.len() {
            return None;
        }
        let key = RecordKey(
            self.bytes[self.offset..self.offset + 16]
                .try_into()
                .expect("validated page"),
        );
        let start = self.offset + ENTRY_HEADER;
        let end = start + u16_at(self.bytes, self.offset + 16);
        self.offset = end;
        Some((key, &self.bytes[start..end]))
    }
}
fn u16_at(bytes: &[u8], offset: usize) -> usize {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]]) as usize
}
pub fn validate(bytes: &[u8]) -> Result<(), StoreError> {
    if bytes.len() != PAGE_BYTES
        || bytes.get(..8) != Some(MAGIC)
        || bytes[8..16].iter().all(|byte| *byte == 0)
        || bytes[20..HEADER].iter().any(|byte| *byte != 0)
    {
        return Err(StoreError::Corrupt);
    }
    let used = u16_at(bytes, 18);
    if !(HEADER..=PAGE_BYTES).contains(&used) || bytes[used..].iter().any(|byte| *byte != 0) {
        return Err(StoreError::Corrupt);
    }
    let mut offset = HEADER;
    let mut previous = None;
    let mut count = 0;
    while offset < used {
        let head = offset + ENTRY_HEADER;
        if head > used {
            return Err(StoreError::Corrupt);
        }
        let key = RecordKey(
            bytes[offset..offset + 16]
                .try_into()
                .map_err(|_| StoreError::Corrupt)?,
        );
        let length = u16_at(bytes, offset + 16);
        if length > MAX_VALUE_BYTES
            || head + length > used
            || previous.is_some_and(|last| key <= last)
        {
            return Err(StoreError::Corrupt);
        }
        previous = Some(key);
        count += 1;
        offset = head + length;
    }
    if count != u16_at(bytes, 16) {
        return Err(StoreError::Corrupt);
    }
    Ok(())
}
