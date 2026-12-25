#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
pub mod collection;
mod migration;
pub mod page;
pub mod plan;
mod quota;
mod reclaim;
use alloc::{boxed::Box, vec, vec::Vec};
use gen_crypto::digest;
use gen_hal::services::{BlockDevice, SECTOR_SIZE};
pub use plan::WritePlan;
pub use reclaim::ReclaimProgress;

pub const OBJECT_CAPACITY: usize = 512;
pub const MAX_OBJECT_BYTES: usize = 2 * 1024 * 1024;
const HEAD_BYTES: usize = 65536;
const HEAD_SECTORS: u64 = (HEAD_BYTES / SECTOR_SIZE) as u64;
const DATA_START: u64 = HEAD_SECTORS * 2;
const V1_ENTRY_BYTES: usize = 88;
const V2_ENTRY_BYTES: usize = 104;
const V2_ROOT_START: usize = 4096;
const RESERVATION_CAPACITY: usize = 64;
const RESERVATION_BYTES: usize = 56;
const MAGIC: &[u8; 8] = b"OGST\x01\0\0\0";
const MAGIC_V2: &[u8; 8] = b"OGST\x02\0\0\0";
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Version {
    V1,
    V2,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoreError {
    Unformatted,
    Corrupt,
    Capacity,
    NotFound,
    Io,
    Poisoned,
    Busy,
    Unsupported,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VolumeState {
    Blank,
    Installed,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct ObjectId(pub [u8; 32]);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EntryKind {
    Object,
    Collection,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReservationId {
    pub owner: ObjectId,
    pub operation: u64,
}
#[derive(Clone, Copy, Debug)]
struct Reservation {
    id: ReservationId,
    remaining: u64,
    initial: u64,
}
#[derive(Clone, Copy, Debug)]
struct Entry {
    key: ObjectId,
    sector: u64,
    length: u32,
    revision: u64,
    digest: [u8; 32],
    kind: EntryKind,
    live_sectors: u64,
    records: u64,
}
#[derive(Clone)]
struct Directory {
    version: Version,
    reservations: Box<[Option<Reservation>]>,
    generation: u64,
    bank: u8,
    tail: u64,
    // Directory snapshots outlive individual I/O calls. Keep their bounded
    // backing off the supervisor stack, including during nested transactions.
    entries: Box<[Option<Entry>]>,
}
pub struct ObjectStore<D: BlockDevice> {
    device: D,
    directory: Directory,
    bank_sectors: u64,
    poisoned: bool,
    reclaim: Option<Box<reclaim::Job>>,
}
pub struct Object {
    pub revision: u64,
    pub bytes: Vec<u8>,
}
pub struct Transaction<'a, D: BlockDevice> {
    store: &'a mut ObjectStore<D>,
    // The snapshot descriptor is retained across I/O alongside its already
    // allocated tables. Keep it off the supervisor stack as v2 adds quota state.
    next: Box<Directory>,
    plan: Option<WritePlan>,
    reservation: Option<ReservationId>,
}
fn sectors(length: usize) -> u64 {
    length.max(1).div_ceil(SECTOR_SIZE) as u64
}
impl<D: BlockDevice> ObjectStore<D> {
    /// Read-only classification. A zeroed pair of headers is not proof that a
    /// device is blank: scan the entire dedicated volume before provisioning.
    pub fn probe(device: &mut D) -> Result<VolumeState, StoreError> {
        if device.sector_count() < DATA_START + 32 {
            return Err(StoreError::Capacity);
        }
        let first = read_header(device, 0)?;
        let second = read_header(device, HEAD_SECTORS)?;
        let banks = (device.sector_count() - DATA_START) / 2;
        if decode_header(&first, banks).is_ok() || decode_header(&second, banks).is_ok() {
            return Ok(VolumeState::Installed);
        }
        if first.iter().chain(second.iter()).any(|b| *b != 0) {
            return Err(StoreError::Corrupt);
        }
        let mut buffer = [0; SECTOR_SIZE * 16];
        let mut sector = DATA_START;
        while sector < device.sector_count() {
            let count = (device.sector_count() - sector).min(16) as usize;
            device
                .read_sectors(sector, &mut buffer[..count * SECTOR_SIZE])
                .map_err(|_| StoreError::Io)?;
            if buffer[..count * SECTOR_SIZE].iter().any(|b| *b != 0) {
                return Err(StoreError::Corrupt);
            }
            sector += count as u64;
        }
        Ok(VolumeState::Blank)
    }
    pub fn mount(mut device: D) -> Result<Self, StoreError> {
        if device.sector_count() < DATA_START + 32 {
            return Err(StoreError::Capacity);
        }
        let bank_sectors = (device.sector_count() - DATA_START) / 2;
        // Decode sequentially: retaining both raw headers and both decoded
        // directories simultaneously would add a needless 64 KiB peak.
        let first = read_header(&mut device, 0)?;
        let first_blank = first.iter().all(|b| *b == 0);
        let a = decode_header(&first, bank_sectors);
        drop(first);
        let second = read_header(&mut device, HEAD_SECTORS)?;
        let second_blank = second.iter().all(|b| *b == 0);
        let b = decode_header(&second, bank_sectors);
        drop(second);
        let directory = match (a, b) {
            (Ok(a), Ok(b)) => {
                if a.version != b.version {
                    return Err(StoreError::Corrupt);
                }
                if a.generation >= b.generation { a } else { b }
            }
            (Ok(a), _) => a,
            (_, Ok(b)) => b,
            _ => {
                return Err(if first_blank && second_blank {
                    StoreError::Unformatted
                } else {
                    StoreError::Corrupt
                });
            }
        };
        Ok(Self {
            device,
            directory,
            bank_sectors,
            poisoned: false,
            reclaim: None,
        })
    }
    /// Explicit provisioning only: never called automatically after a corrupt mount.
    pub fn format(device: D) -> Result<Self, StoreError> {
        Self::format_version(device, Version::V1)
    }
    /// Explicit provisioning of a separate blank v2 volume, never a conversion.
    pub fn format_v2(device: D) -> Result<Self, StoreError> {
        Self::format_version(device, Version::V2)
    }
    fn format_version(mut device: D, version: Version) -> Result<Self, StoreError> {
        if Self::probe(&mut device)? != VolumeState::Blank {
            return Err(StoreError::Corrupt);
        }
        if device.sector_count() < DATA_START + 32 {
            return Err(StoreError::Capacity);
        }
        let first = read_header(&mut device, 0)?;
        let second = read_header(&mut device, HEAD_SECTORS)?;
        if first.iter().chain(second.iter()).any(|b| *b != 0) {
            return Err(StoreError::Corrupt);
        }
        let bank_sectors = (device.sector_count() - DATA_START) / 2;
        let directory = Directory {
            version,
            reservations: vec![None; RESERVATION_CAPACITY].into_boxed_slice(),
            generation: 1,
            bank: 0,
            tail: DATA_START,
            entries: vec![None; OBJECT_CAPACITY].into_boxed_slice(),
        };
        let mut store = Self {
            device,
            directory,
            bank_sectors,
            poisoned: false,
            reclaim: None,
        };
        store.persist_directory(&store.directory.clone())?;
        Ok(store)
    }
    pub fn into_device(self) -> D {
        self.device
    }
    /// Final durability barrier. An uncertain flush poisons future commits.
    pub fn synchronize(&mut self) -> Result<(), StoreError> {
        if self.poisoned {
            return Err(StoreError::Poisoned);
        }
        if self.device.flush().is_err() {
            self.poisoned = true;
            return Err(StoreError::Io);
        }
        Ok(())
    }
    pub fn version(&self) -> Version {
        self.directory.version
    }
    pub fn generation(&self) -> u64 {
        self.directory.generation
    }
    pub fn contains(&self, id: ObjectId) -> bool {
        self.directory.entries.iter().flatten().any(|e| e.key == id)
    }
    pub fn keys(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.directory.entries.iter().flatten().map(|e| e.key)
    }
    /// Retained object bytes; collections include their sector-rounded values
    /// and tree nodes, rather than reporting only the 8 KiB root node.
    pub fn used_bytes(&self) -> u64 {
        self.directory
            .entries
            .iter()
            .flatten()
            .map(|e| match e.kind {
                EntryKind::Object => e.length as u64,
                EntryKind::Collection => e.live_sectors * SECTOR_SIZE as u64,
            })
            .sum()
    }
    /// Revision from the mounted, validated directory, without reading payload.
    /// A poisoned store cannot authorize reuse of a previously loaded object.
    pub fn object_revision(&self, id: ObjectId) -> Result<u64, StoreError> {
        if self.poisoned {
            return Err(StoreError::Poisoned);
        }
        self.directory
            .entries
            .iter()
            .flatten()
            .find(|e| e.key == id)
            .map(|e| e.revision)
            .ok_or(StoreError::NotFound)
    }
    pub fn object_length(&self, id: ObjectId) -> Result<usize, StoreError> {
        if self.poisoned {
            return Err(StoreError::Poisoned);
        }
        let entry = self
            .directory
            .entries
            .iter()
            .flatten()
            .find(|e| e.key == id)
            .ok_or(StoreError::NotFound)?;
        if entry.kind != EntryKind::Object {
            return Err(StoreError::Unsupported);
        }
        Ok(entry.length as usize)
    }
    pub fn read(&mut self, id: ObjectId) -> Result<Object, StoreError> {
        if self.poisoned {
            return Err(StoreError::Poisoned);
        }
        let entry = *self
            .directory
            .entries
            .iter()
            .flatten()
            .find(|e| e.key == id)
            .ok_or(StoreError::NotFound)?;
        if entry.kind != EntryKind::Object {
            return Err(StoreError::Unsupported);
        }
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(entry.length as usize)
            .map_err(|_| StoreError::Capacity)?;
        bytes.resize(entry.length as usize, 0);
        let whole = bytes.len() / SECTOR_SIZE * SECTOR_SIZE;
        let (full, tail) = bytes.split_at_mut(whole);
        if !full.is_empty() {
            self.device
                .read_sectors(entry.sector, full)
                .map_err(|_| StoreError::Io)?;
        }
        if !tail.is_empty() {
            let mut block = [0; SECTOR_SIZE];
            self.device
                .read_sector(entry.sector + (whole / SECTOR_SIZE) as u64, &mut block)
                .map_err(|_| StoreError::Io)?;
            tail.copy_from_slice(&block[..tail.len()]);
        }
        if digest(&bytes) != entry.digest {
            return Err(StoreError::Corrupt);
        }
        Ok(Object {
            revision: entry.revision,
            bytes,
        })
    }
    /// Read a complete object into caller-owned scratch. No allocation and no
    /// unauthenticated range reads: the digest covers all returned bytes.
    pub fn read_into(&mut self, id: ObjectId, out: &mut [u8]) -> Result<(u64, usize), StoreError> {
        if self.poisoned {
            return Err(StoreError::Poisoned);
        }
        let entry = *self
            .directory
            .entries
            .iter()
            .flatten()
            .find(|entry| entry.key == id)
            .ok_or(StoreError::NotFound)?;
        if entry.kind != EntryKind::Object {
            return Err(StoreError::Unsupported);
        }
        let length = entry.length as usize;
        let out = out.get_mut(..length).ok_or(StoreError::Capacity)?;
        let whole = length / SECTOR_SIZE * SECTOR_SIZE;
        if whole != 0 {
            self.device
                .read_sectors(entry.sector, &mut out[..whole])
                .map_err(|_| StoreError::Io)?;
        }
        if whole != length {
            let mut block = [0; SECTOR_SIZE];
            self.device
                .read_sector(entry.sector + (whole / SECTOR_SIZE) as u64, &mut block)
                .map_err(|_| StoreError::Io)?;
            out[whole..].copy_from_slice(&block[..length - whole]);
        }
        if digest(out) != entry.digest {
            out.fill(0);
            return Err(StoreError::Corrupt);
        }
        Ok((entry.revision, length))
    }
    /// Exact, consumed reservation. Unlike legacy `begin`, this entry point
    /// never runs a compaction as a hidden side effect. The caller may reclaim
    /// outside its latency-sensitive operation, then retry the unchanged plan.
    pub fn begin_bounded(&mut self, plan: WritePlan) -> Result<Transaction<'_, D>, StoreError> {
        self.begin_with_reservation(plan, None)
    }
    pub fn begin_reserved(
        &mut self,
        plan: WritePlan,
        reservation: ReservationId,
    ) -> Result<Transaction<'_, D>, StoreError> {
        self.begin_with_reservation(plan, Some(reservation))
    }
    fn begin_with_reservation(
        &mut self,
        plan: WritePlan,
        reservation: Option<ReservationId>,
    ) -> Result<Transaction<'_, D>, StoreError> {
        if self.poisoned {
            return Err(StoreError::Poisoned);
        }
        if self.reclaim.is_some() {
            return Err(StoreError::Busy);
        }
        let end = DATA_START + (u64::from(self.directory.bank) + 1) * self.bank_sectors;
        if self
            .directory
            .tail
            .checked_add(plan.sectors())
            .ok_or(StoreError::Capacity)?
            > end
        {
            return Err(StoreError::Capacity);
        }
        let free = self
            .directory
            .entries
            .iter()
            .filter(|entry| entry.is_none())
            .count();
        let new = plan.keys().filter(|key| !self.contains(*key)).count();
        if new > free {
            return Err(StoreError::Capacity);
        }
        self.admit_plan(&plan, reservation)?;
        let mut next = self.directory.clone();
        next.generation = next.generation.checked_add(1).ok_or(StoreError::Capacity)?;
        Ok(Transaction {
            store: self,
            next: Box::new(next),
            plan: Some(plan),
            reservation,
        })
    }
    pub fn begin(&mut self, reserve_bytes: usize) -> Result<Transaction<'_, D>, StoreError> {
        if self.poisoned {
            return Err(StoreError::Poisoned);
        }
        if self.reclaim.is_some() {
            return Err(StoreError::Busy);
        }
        let reserve = sectors(reserve_bytes);
        let end = DATA_START + (u64::from(self.directory.bank) + 1) * self.bank_sectors;
        if reserve > self.bank_sectors {
            return Err(StoreError::Capacity);
        }
        if self
            .directory
            .tail
            .checked_add(reserve)
            .ok_or(StoreError::Capacity)?
            > end
        {
            self.compact()?;
        }
        let end = DATA_START + (u64::from(self.directory.bank) + 1) * self.bank_sectors;
        if self.directory.tail + reserve > end {
            return Err(StoreError::Capacity);
        }
        let mut next = self.directory.clone();
        next.generation = next.generation.checked_add(1).ok_or(StoreError::Capacity)?;
        Ok(Transaction {
            store: self,
            next: Box::new(next),
            plan: None,
            reservation: None,
        })
    }
    fn persist_directory(&mut self, directory: &Directory) -> Result<(), StoreError> {
        let data = encode_header(directory);
        let start = (directory.generation & 1) * HEAD_SECTORS;
        // Data first, then alternate complete directory, then durable acknowledgement.
        let result = (|| {
            self.device.flush()?;
            self.device.write_sectors(start, &data)?;
            self.device.flush()
        })();
        if result.is_err() {
            self.poisoned = true;
            return Err(StoreError::Io);
        }
        Ok(())
    }
    pub fn compact(&mut self) -> Result<(), StoreError> {
        self.start_reclaim()?;
        while self.reclaim_step(16)? != ReclaimProgress::Complete {}
        Ok(())
    }
}
impl<D: BlockDevice> Transaction<'_, D> {
    /// Read the still-committed source while building a separate destination
    /// collection in this transaction. Intended for verified offline migration.
    pub fn read_original(&mut self, id: ObjectId) -> Result<Object, StoreError> {
        self.store.read(id)
    }

    pub fn revision(&self) -> u64 {
        self.next.generation
    }
    pub fn put(&mut self, key: ObjectId, bytes: &[u8]) -> Result<(), StoreError> {
        if self.store.poisoned {
            return Err(StoreError::Poisoned);
        }
        if bytes.len() > MAX_OBJECT_BYTES {
            return Err(StoreError::Capacity);
        }
        if let Some(plan) = &self.plan {
            plan.check(key, bytes.len())?;
        }
        let index = self
            .next
            .entries
            .iter()
            .position(|e| e.is_some_and(|e| e.key == key))
            .or_else(|| self.next.entries.iter().position(Option::is_none))
            .ok_or(StoreError::Capacity)?;
        if self.next.entries[index].is_some_and(|e| e.kind != EntryKind::Object) {
            return Err(StoreError::Unsupported);
        }
        let old = self.next.entries[index].map_or(0, |e| e.live_sectors);
        let live = self
            .next
            .live_sectors()?
            .checked_sub(old)
            .and_then(|v| v.checked_add(sectors(bytes.len())))
            .ok_or(StoreError::Capacity)?;
        self.admit_live(live)?;
        let end = DATA_START + (u64::from(self.next.bank) + 1) * self.store.bank_sectors;
        if self
            .next
            .tail
            .checked_add(sectors(bytes.len()))
            .ok_or(StoreError::Capacity)?
            > end
        {
            return Err(StoreError::Capacity);
        }
        let start = self.next.tail;
        let whole = bytes.len() / SECTOR_SIZE * SECTOR_SIZE;
        let written = (|| {
            if whole > 0 {
                self.store.device.write_sectors(start, &bytes[..whole])?;
            }
            if whole != bytes.len() || bytes.is_empty() {
                let mut block = [0; SECTOR_SIZE];
                block[..bytes.len() - whole].copy_from_slice(&bytes[whole..]);
                self.store
                    .device
                    .write_sector(start + (whole / SECTOR_SIZE) as u64, &block)?;
            }
            Ok::<(), gen_hal::services::DeviceError>(())
        })();
        if written.is_err() {
            self.store.poisoned = true;
            return Err(StoreError::Io);
        }
        self.next.entries[index] = Some(Entry {
            key,
            sector: start,
            length: bytes.len() as u32,
            revision: self.next.generation,
            digest: digest(bytes),
            kind: EntryKind::Object,
            live_sectors: sectors(bytes.len()),
            records: 0,
        });
        self.next.tail += sectors(bytes.len());
        if let Some(plan) = &mut self.plan {
            plan.consume(key);
        }
        Ok(())
    }
    pub fn remove(&mut self, key: ObjectId) {
        for entry in &mut self.next.entries {
            if entry.is_some_and(|e| e.key == key) {
                *entry = None;
            }
        }
    }
    pub fn commit(mut self) -> Result<(), StoreError> {
        if self.store.poisoned {
            return Err(StoreError::Poisoned);
        }
        if self.plan.as_ref().is_some_and(|plan| !plan.complete()) {
            return Err(StoreError::Capacity);
        }
        self.consume_reservation()?;
        self.store.persist_directory(&self.next)?;
        self.store.directory = *self.next;
        Ok(())
    }
}
fn read_header(device: &mut impl BlockDevice, start: u64) -> Result<Vec<u8>, StoreError> {
    let mut bytes = vec![0; HEAD_BYTES];
    device
        .read_sectors(start, &mut bytes)
        .map_err(|_| StoreError::Io)?;
    Ok(bytes)
}
fn encode_header(d: &Directory) -> Vec<u8> {
    let mut bytes = vec![0; HEAD_BYTES];
    encode_header_into(d, &mut bytes);
    bytes
}
fn encode_header_into(d: &Directory, bytes: &mut [u8]) {
    bytes.fill(0);
    bytes[..8].copy_from_slice(if d.version == Version::V1 {
        MAGIC
    } else {
        MAGIC_V2
    });
    bytes[8..16].copy_from_slice(&d.generation.to_le_bytes());
    bytes[16] = d.bank;
    bytes[24..32].copy_from_slice(&d.tail.to_le_bytes());
    let count = d.entries.iter().flatten().count();
    bytes[32..36].copy_from_slice(&(count as u32).to_le_bytes());
    if d.version == Version::V2 {
        let count = d.reservations.iter().flatten().count();
        bytes[36..40].copy_from_slice(&(count as u32).to_le_bytes());
        for (i, r) in d.reservations.iter().flatten().enumerate() {
            let offset = 64 + i * RESERVATION_BYTES;
            bytes[offset..offset + 32].copy_from_slice(&r.id.owner.0);
            bytes[offset + 32..offset + 40].copy_from_slice(&r.id.operation.to_le_bytes());
            bytes[offset + 40..offset + 48].copy_from_slice(&r.remaining.to_le_bytes());
            bytes[offset + 48..offset + 56].copy_from_slice(&r.initial.to_le_bytes());
        }
    }
    let (base, size) = if d.version == Version::V1 {
        (64, V1_ENTRY_BYTES)
    } else {
        (V2_ROOT_START, V2_ENTRY_BYTES)
    };
    for (i, e) in d.entries.iter().flatten().enumerate() {
        let offset = base + i * size;
        bytes[offset..offset + 32].copy_from_slice(&e.key.0);
        bytes[offset + 32..offset + 40].copy_from_slice(&e.sector.to_le_bytes());
        bytes[offset + 40..offset + 44].copy_from_slice(&e.length.to_le_bytes());
        bytes[offset + 48..offset + 56].copy_from_slice(&e.revision.to_le_bytes());
        bytes[offset + 56..offset + 88].copy_from_slice(&e.digest);
        if d.version == Version::V2 {
            bytes[offset + 44] = if e.kind == EntryKind::Object { 0 } else { 1 };
            bytes[offset + 88..offset + 96].copy_from_slice(&e.live_sectors.to_le_bytes());
            bytes[offset + 96..offset + 104].copy_from_slice(&e.records.to_le_bytes());
        }
    }
    let hash = digest(&bytes[..HEAD_BYTES - 32]);
    bytes[HEAD_BYTES - 32..].copy_from_slice(&hash);
}
fn decode_header(bytes: &[u8], bank_sectors: u64) -> Result<Directory, StoreError> {
    let invalid = StoreError::Corrupt;
    if bytes.len() != HEAD_BYTES || digest(&bytes[..HEAD_BYTES - 32]) != bytes[HEAD_BYTES - 32..] {
        return Err(invalid);
    }
    let version = if &bytes[..8] == MAGIC {
        Version::V1
    } else if &bytes[..8] == MAGIC_V2 {
        Version::V2
    } else {
        return Err(invalid);
    };
    let u64_at = |i: usize| u64::from_le_bytes(bytes[i..i + 8].try_into().expect("bounded header"));
    let u32_at = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().expect("bounded header"));
    let generation = u64_at(8);
    let bank = bytes[16];
    let tail = u64_at(24);
    let count = u32_at(32) as usize;
    if generation == 0 || bank > 1 || count > OBJECT_CAPACITY {
        return Err(invalid);
    }
    let start = DATA_START + u64::from(bank) * bank_sectors;
    let end = start.checked_add(bank_sectors).ok_or(invalid)?;
    if tail < start || tail > end {
        return Err(invalid);
    }
    let mut d = Directory {
        version,
        reservations: vec![None; RESERVATION_CAPACITY].into_boxed_slice(),
        generation,
        bank,
        tail,
        entries: vec![None; OBJECT_CAPACITY].into_boxed_slice(),
    };
    if version == Version::V2 {
        let count = u32_at(36) as usize;
        if count > RESERVATION_CAPACITY {
            return Err(invalid);
        }
        for i in 0..count {
            let offset = 64 + i * RESERVATION_BYTES;
            let r = Reservation {
                id: ReservationId {
                    owner: ObjectId(bytes[offset..offset + 32].try_into().map_err(|_| invalid)?),
                    operation: u64_at(offset + 32),
                },
                remaining: u64_at(offset + 40),
                initial: u64_at(offset + 48),
            };
            if r.id.operation == 0
                || r.initial == 0
                || r.remaining > r.initial
                || r.initial > bank_sectors
                || d.reservations[..i]
                    .iter()
                    .flatten()
                    .any(|old| old.id == r.id)
            {
                return Err(invalid);
            }
            d.reservations[i] = Some(r);
        }
    }
    let (base, size) = if version == Version::V1 {
        (64, V1_ENTRY_BYTES)
    } else {
        (V2_ROOT_START, V2_ENTRY_BYTES)
    };
    for i in 0..count {
        let offset = base + i * size;
        let length = u32_at(offset + 40);
        let kind = if version == Version::V1 {
            EntryKind::Object
        } else {
            match bytes[offset + 44] {
                0 => EntryKind::Object,
                1 => EntryKind::Collection,
                _ => return Err(invalid),
            }
        };
        let e = Entry {
            key: ObjectId(bytes[offset..offset + 32].try_into().map_err(|_| invalid)?),
            sector: u64_at(offset + 32),
            length,
            revision: u64_at(offset + 48),
            digest: bytes[offset + 56..offset + 88]
                .try_into()
                .map_err(|_| invalid)?,
            kind,
            live_sectors: if version == Version::V1 {
                sectors(length as usize)
            } else {
                u64_at(offset + 88)
            },
            records: if version == Version::V1 {
                0
            } else {
                u64_at(offset + 96)
            },
        };
        let stop = e
            .sector
            .checked_add(sectors(e.length as usize))
            .ok_or(invalid)?;
        if e.length as usize > MAX_OBJECT_BYTES
            || e.revision == 0
            || e.revision > generation
            || e.sector < start
            || stop > tail
            || e.live_sectors > bank_sectors
            || (e.kind == EntryKind::Object
                && (e.live_sectors != sectors(e.length as usize) || e.records != 0))
            || (e.kind == EntryKind::Collection && (e.length != 8192 || e.live_sectors < 16))
            || d.entries[..i].iter().flatten().any(|old| {
                old.key == e.key
                    || (old.sector < stop && e.sector < old.sector + sectors(old.length as usize))
            })
        {
            return Err(invalid);
        }
        d.entries[i] = Some(e);
    }
    let live = d
        .entries
        .iter()
        .flatten()
        .try_fold(0u64, |a, e| a.checked_add(e.live_sectors))
        .ok_or(invalid)?;
    let reserved = d
        .reservations
        .iter()
        .flatten()
        .try_fold(0u64, |a, r| a.checked_add(r.remaining))
        .ok_or(invalid)?;
    if live
        .checked_add(reserved)
        .is_none_or(|sum| sum > bank_sectors)
        || encode_header(&d) != bytes
    {
        return Err(invalid);
    }
    Ok(d)
}
