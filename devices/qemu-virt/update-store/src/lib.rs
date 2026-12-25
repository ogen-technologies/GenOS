//! QEMU reference disk only. Two OS slots and redundant control records;
//! the provisioned data area is never touched by an update. Not a physical BSP.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
use alloc::vec::Vec;
use gen_hal::{
    services::{BlockDevice, DeviceError, SECTOR_SIZE},
    update::{Recovery, Slot, Trial, UpdateStorage},
};
use gen_update::{sha256, transaction::Journal};
use serde::{Deserialize, Serialize};
pub const DISK_BYTES: u64 = 64 * 1024 * 1024;
pub const SLOT_BYTES: u64 = 24 * 1024 * 1024;
pub const DATA_OFFSET: u64 = 2 * SLOT_BYTES + 8192;
const RECORD: usize = 4096;
const MAGIC: &[u8; 8] = b"OGENAB01";
#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct Image {
    slot: u8,
    bytes: u64,
    hash: [u8; 32],
    sequence: u64,
}
impl Image {
    fn trial(&self) -> Trial {
        Trial {
            slot: if self.slot == 0 { Slot::A } else { Slot::B },
            bytes: self.bytes,
            sha256: self.hash,
            sequence: self.sequence,
        }
    }
    fn valid(&self) -> bool {
        self.slot <= 1 && self.bytes > 0 && self.bytes <= SLOT_BYTES && self.sequence > 0
    }
}
impl From<Trial> for Image {
    fn from(t: Trial) -> Self {
        Self {
            slot: u8::from(t.slot == Slot::B),
            bytes: t.bytes,
            hash: t.sha256,
            sequence: t.sequence,
        }
    }
}
#[derive(Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct Record {
    schema: u32,
    generation: u64,
    confirmed: Image,
    pending: Option<Image>,
    attempted: bool,
    floor: u64,
    journal: Vec<u8>,
    checkpoint: Vec<u8>,
}
impl Record {
    fn valid(&self) -> bool {
        self.schema == 1
            && self.generation > 0
            && self.confirmed.valid()
            && self.floor >= self.confirmed.sequence
            && self.journal.len() <= 1024
            && self.checkpoint.len() <= 1024
            && self.pending.as_ref().is_none_or(|p| {
                p.valid()
                    && p.slot != self.confirmed.slot
                    && p.sequence > self.confirmed.sequence
                    && p.sequence == self.floor
            })
            && (!self.attempted || self.pending.is_some())
    }
}
pub struct Store<D: BlockDevice> {
    disk: D,
    record: Record,
    index: usize,
}
fn decode(bytes: &[u8; RECORD]) -> Option<Record> {
    if &bytes[..8] != MAGIC || sha256(&bytes[..RECORD - 32]) != bytes[RECORD - 32..] {
        return None;
    }
    let length = u32::from_le_bytes(bytes[8..12].try_into().ok()?) as usize;
    if length == 0
        || length > RECORD - 44
        || bytes[12 + length..RECORD - 32].iter().any(|b| *b != 0)
    {
        return None;
    }
    let record: Record = serde_json::from_slice(&bytes[12..12 + length]).ok()?;
    record.valid().then_some(record)
}
fn encode(record: &Record) -> Result<[u8; RECORD], DeviceError> {
    if !record.valid() {
        return Err(DeviceError::Failed);
    }
    let payload = serde_json::to_vec(record).map_err(|_| DeviceError::Failed)?;
    if payload.len() > RECORD - 44 {
        return Err(DeviceError::Bounds);
    }
    let mut bytes = [0; RECORD];
    bytes[..8].copy_from_slice(MAGIC);
    bytes[8..12].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    bytes[12..12 + payload.len()].copy_from_slice(&payload);
    let hash = sha256(&bytes[..RECORD - 32]);
    bytes[RECORD - 32..].copy_from_slice(&hash);
    Ok(bytes)
}
impl<D: BlockDevice> Store<D> {
    /// Explicit factory initialization on a new, empty reference disk. The image
    /// bytes must already have been written by the factory, not by a UI effect.
    pub fn initialize(mut disk: D, confirmed: Trial) -> Result<Self, DeviceError> {
        if disk.sector_count() != DISK_BYTES / SECTOR_SIZE as u64 || confirmed.slot != Slot::A {
            return Err(DeviceError::Bounds);
        }
        let mut bytes = [0; 2 * RECORD];
        disk.read_sectors(0, &mut bytes)?;
        if bytes.iter().any(|b| *b != 0) {
            return Err(DeviceError::ReadOnly);
        }
        let record = Record {
            schema: 1,
            generation: 1,
            confirmed: confirmed.into(),
            pending: None,
            attempted: false,
            floor: confirmed.sequence,
            journal: Vec::new(),
            checkpoint: Vec::new(),
        };
        disk.write_sectors(0, &encode(&record)?)?;
        disk.flush()?;
        Ok(Self {
            disk,
            record,
            index: 0,
        })
    }
    pub fn open(mut disk: D) -> Result<Self, DeviceError> {
        if disk.sector_count() != DISK_BYTES / SECTOR_SIZE as u64 {
            return Err(DeviceError::Bounds);
        }
        let mut bytes = [0; RECORD];
        disk.read_sectors(0, &mut bytes)?;
        let a = decode(&bytes);
        disk.read_sectors((RECORD / SECTOR_SIZE) as u64, &mut bytes)?;
        let b = decode(&bytes);
        let (record, index) = match (a, b) {
            (Some(a), Some(b)) if a.generation == b.generation && a != b => {
                return Err(DeviceError::Failed);
            }
            (Some(a), Some(b)) => {
                if a.generation >= b.generation {
                    (a, 0)
                } else {
                    (b, 1)
                }
            }
            (Some(a), None) => (a, 0),
            (None, Some(b)) => (b, 1),
            _ => return Err(DeviceError::Failed),
        };
        Ok(Self {
            disk,
            record,
            index,
        })
    }
    fn commit(&mut self, mut next: Record) -> Result<(), DeviceError> {
        next.generation = self
            .record
            .generation
            .checked_add(1)
            .ok_or(DeviceError::Failed)?;
        let index = 1 - self.index;
        self.disk
            .write_sectors((index * RECORD / SECTOR_SIZE) as u64, &encode(&next)?)?;
        self.disk.flush()?;
        self.record = next;
        self.index = index;
        Ok(())
    }
    pub fn confirmed(&self) -> Trial {
        self.record.confirmed.trial()
    }
    pub fn pending(&self) -> Option<Trial> {
        self.record.pending.as_ref().map(Image::trial)
    }
    pub fn journal(&self) -> &[u8] {
        &self.record.journal
    }
    pub fn checkpoint(&self) -> Result<gen_update::metadata::Checkpoint, DeviceError> {
        if self.record.checkpoint.is_empty() {
            return Ok(gen_update::metadata::Checkpoint::default());
        }
        serde_json::from_slice(&self.record.checkpoint).map_err(|_| DeviceError::Failed)
    }
    pub fn save_checkpoint(
        &mut self,
        value: &gen_update::metadata::Checkpoint,
    ) -> Result<(), DeviceError> {
        let mut next = self.record.clone();
        next.checkpoint = serde_json::to_vec(value).map_err(|_| DeviceError::Failed)?;
        self.commit(next)
    }
    /// Independent boot owner consumes the trial *before* executing it. A crash
    /// after this commit always selects the prior confirmed image on next boot.
    pub fn select_boot(&mut self) -> Result<Trial, DeviceError> {
        let mut next = self.record.clone();
        if let Some(pending) = next.pending.as_ref() {
            if !next.attempted {
                let trial = pending.trial();
                next.attempted = true;
                self.commit(next)?;
                return Ok(trial);
            }
            next.pending = None;
            next.attempted = false;
            self.commit(next)?;
        }
        Ok(self.confirmed())
    }
    pub const fn slot_offset(slot: Slot) -> u64 {
        8192 + if matches!(slot, Slot::A) {
            0
        } else {
            SLOT_BYTES
        }
    }
    fn transfer(
        &mut self,
        slot: Slot,
        offset: u64,
        bytes: &mut [u8],
        write: bool,
    ) -> Result<(), DeviceError> {
        if offset
            .checked_add(bytes.len() as u64)
            .is_none_or(|end| end > SLOT_BYTES)
        {
            return Err(DeviceError::Bounds);
        }
        let mut cursor = 0;
        while cursor < bytes.len() {
            let absolute = Self::slot_offset(slot) + offset + cursor as u64;
            let sector = absolute / SECTOR_SIZE as u64;
            let within = (absolute % SECTOR_SIZE as u64) as usize;
            if !write && within == 0 && bytes.len() - cursor >= SECTOR_SIZE {
                let count = (bytes.len() - cursor) / SECTOR_SIZE * SECTOR_SIZE;
                self.disk
                    .read_sectors(sector, &mut bytes[cursor..cursor + count])?;
                cursor += count;
                continue;
            }
            let count = core::cmp::min(SECTOR_SIZE - within, bytes.len() - cursor);
            let mut block = [0; SECTOR_SIZE];
            if !write || within != 0 || count != SECTOR_SIZE {
                self.disk.read_sector(sector, &mut block)?;
            }
            if write {
                block[within..within + count].copy_from_slice(&bytes[cursor..cursor + count]);
                self.disk.write_sector(sector, &block)?;
            } else {
                bytes[cursor..cursor + count].copy_from_slice(&block[within..within + count]);
            }
            cursor += count;
        }
        Ok(())
    }
}
impl<D: BlockDevice> UpdateStorage for Store<D> {
    fn recovery(&self) -> Recovery {
        Recovery::IndependentAb
    }
    fn confirmed_slot(&self) -> Slot {
        self.confirmed().slot
    }
    fn capacity(&self, _: Slot) -> u64 {
        SLOT_BYTES
    }
    fn write_inactive(&mut self, slot: Slot, offset: u64, bytes: &[u8]) -> Result<(), DeviceError> {
        if slot == self.confirmed_slot()
            || self.record.pending.is_some()
            || bytes.len() > gen_update::CHUNK_BYTES
        {
            return Err(DeviceError::ReadOnly);
        }
        if offset
            .checked_add(bytes.len() as u64)
            .is_none_or(|end| end > SLOT_BYTES)
        {
            return Err(DeviceError::Bounds);
        }
        if offset.is_multiple_of(SECTOR_SIZE as u64) {
            let aligned = bytes.len() / SECTOR_SIZE * SECTOR_SIZE;
            self.disk.write_sectors(
                (Self::slot_offset(slot) + offset) / SECTOR_SIZE as u64,
                &bytes[..aligned],
            )?;
            if aligned == bytes.len() {
                return Ok(());
            }
            let mut scratch = [0; SECTOR_SIZE];
            scratch[..bytes.len() - aligned].copy_from_slice(&bytes[aligned..]);
            return self.transfer(
                slot,
                offset + aligned as u64,
                &mut scratch[..bytes.len() - aligned],
                true,
            );
        }
        // Fixed, sector-sized scratch; no image or transfer-sized allocation.
        for (i, chunk) in bytes.chunks(SECTOR_SIZE).enumerate() {
            let mut scratch = [0; SECTOR_SIZE];
            scratch[..chunk.len()].copy_from_slice(chunk);
            let position = offset
                .checked_add((i * SECTOR_SIZE) as u64)
                .ok_or(DeviceError::Bounds)?;
            self.transfer(slot, position, &mut scratch[..chunk.len()], true)?;
        }
        Ok(())
    }
    fn read(&mut self, slot: Slot, offset: u64, bytes: &mut [u8]) -> Result<(), DeviceError> {
        self.transfer(slot, offset, bytes, false)
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        self.disk.flush()
    }
    fn save_journal(&mut self, bytes: &[u8]) -> Result<(), DeviceError> {
        Journal::decode(bytes).map_err(|_| DeviceError::Failed)?;
        let mut next = self.record.clone();
        next.journal = bytes.to_vec();
        self.commit(next)
    }
    fn arm_trial(&mut self, trial: Trial) -> Result<(), DeviceError> {
        let image = Image::from(trial);
        if self.record.pending.as_ref() == Some(&image) && !self.record.attempted {
            return Ok(());
        }
        if !image.valid()
            || trial.slot == self.confirmed_slot()
            || trial.sequence <= self.record.floor
            || self.record.pending.is_some()
        {
            return Err(DeviceError::ReadOnly);
        }
        self.disk.flush()?;
        let mut next = self.record.clone();
        next.floor = trial.sequence;
        next.pending = Some(image);
        next.attempted = false;
        self.commit(next)
    }
    fn confirm_trial(&mut self, trial: Trial) -> Result<(), DeviceError> {
        let image = Image::from(trial);
        if image == self.record.confirmed && self.record.pending.is_none() {
            return Ok(());
        }
        if !self.record.attempted || self.record.pending.as_ref() != Some(&image) {
            return Err(DeviceError::ReadOnly);
        }
        let mut next = self.record.clone();
        next.confirmed = image;
        next.pending = None;
        next.attempted = false;
        next.journal.clear();
        self.commit(next)
    }
}
