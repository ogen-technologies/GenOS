//! Explicit, consumed transaction admission. Collections reserve their bounded
//! copy-on-write path as well as the opaque value, before any I/O begins.
use crate::collection::{CollectionId, MAX_VALUE_BYTES, RecordKey, UPDATE_SECTORS};
use crate::{MAX_OBJECT_BYTES, OBJECT_CAPACITY, ObjectId, StoreError, sectors};
use alloc::vec::Vec;
#[derive(Clone, Copy, Eq, PartialEq)]
enum Key {
    Object(ObjectId),
    Member(CollectionId, RecordKey),
}
impl Key {
    fn root(self) -> ObjectId {
        match self {
            Self::Object(id) => id,
            Self::Member(id, _) => id.0,
        }
    }
}
#[derive(Clone)]
struct Write {
    key: Key,
    maximum: Option<usize>,
    consumed: bool,
}
#[derive(Clone, Default)]
pub struct WritePlan {
    writes: Vec<Write>,
    sectors: u64,
}
impl WritePlan {
    pub const fn new() -> Self {
        Self {
            writes: Vec::new(),
            sectors: 0,
        }
    }
    fn add(&mut self, key: Key, maximum: Option<usize>, cost: u64) -> Result<(), StoreError> {
        if self.writes.len() >= OBJECT_CAPACITY
            || self.writes.iter().any(|w| {
                w.key == key
                    || (w.key.root() == key.root()
                        && matches!(
                            (w.key, key),
                            (Key::Object(_), Key::Member(..)) | (Key::Member(..), Key::Object(_))
                        ))
            })
        {
            return Err(StoreError::Capacity);
        }
        let total = self.sectors.checked_add(cost).ok_or(StoreError::Capacity)?;
        self.writes
            .try_reserve(1)
            .map_err(|_| StoreError::Capacity)?;
        self.writes.push(Write {
            key,
            maximum,
            consumed: false,
        });
        self.sectors = total;
        Ok(())
    }
    pub fn reserve(&mut self, key: ObjectId, maximum: usize) -> Result<(), StoreError> {
        if maximum > MAX_OBJECT_BYTES {
            return Err(StoreError::Capacity);
        }
        self.add(Key::Object(key), Some(maximum), sectors(maximum))
    }
    pub fn reserve_member(
        &mut self,
        id: CollectionId,
        key: RecordKey,
        maximum: usize,
    ) -> Result<(), StoreError> {
        if maximum > MAX_VALUE_BYTES {
            return Err(StoreError::Capacity);
        }
        self.add(
            Key::Member(id, key),
            Some(maximum),
            UPDATE_SECTORS + sectors(maximum),
        )
    }
    pub fn remove_member(&mut self, id: CollectionId, key: RecordKey) -> Result<(), StoreError> {
        self.add(Key::Member(id, key), None, UPDATE_SECTORS)
    }
    pub const fn sectors(&self) -> u64 {
        self.sectors
    }
    pub fn object_count(&self) -> usize {
        self.keys().count()
    }
    pub(crate) fn keys(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.writes
            .iter()
            .enumerate()
            .filter(|(i, w)| {
                w.maximum.is_some()
                    && !self.writes[..*i]
                        .iter()
                        .any(|old| old.maximum.is_some() && old.key.root() == w.key.root())
            })
            .map(|(_, w)| w.key.root())
    }
    pub(crate) fn object_sectors(&self) -> u64 {
        self.writes
            .iter()
            .filter(|w| matches!(w.key, Key::Object(_)))
            .map(|w| sectors(w.maximum.unwrap_or(0)))
            .sum()
    }
    pub(crate) fn object_keys(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.writes.iter().filter_map(|w| {
            if let Key::Object(id) = w.key {
                Some(id)
            } else {
                None
            }
        })
    }
    fn check_key(&self, key: Key, length: Option<usize>) -> Result<(), StoreError> {
        if self.writes.iter().any(|w| {
            w.key == key
                && !w.consumed
                && match (w.maximum, length) {
                    (Some(m), Some(n)) => n <= m,
                    (None, None) => true,
                    _ => false,
                }
        }) {
            Ok(())
        } else {
            Err(StoreError::Capacity)
        }
    }
    pub(crate) fn check(&self, key: ObjectId, length: usize) -> Result<(), StoreError> {
        self.check_key(Key::Object(key), Some(length))
    }
    pub(crate) fn check_member(
        &self,
        id: CollectionId,
        key: RecordKey,
        length: Option<usize>,
    ) -> Result<(), StoreError> {
        self.check_key(Key::Member(id, key), length)
    }
    fn consume_key(&mut self, key: Key) {
        if let Some(w) = self.writes.iter_mut().find(|w| w.key == key) {
            w.consumed = true;
        }
    }
    pub(crate) fn consume(&mut self, key: ObjectId) {
        self.consume_key(Key::Object(key))
    }
    pub(crate) fn consume_member(&mut self, id: CollectionId, key: RecordKey) {
        self.consume_key(Key::Member(id, key))
    }
    pub(crate) fn complete(&self) -> bool {
        self.writes.iter().all(|w| w.consumed)
    }
}
