//! A factory-only, immutable file-volume plan. Parsing checks bounds and GPT
//! binding; the trusted host must separately establish file ownership.
use crate::storage::{Crc32, Header};
pub const PLAN_BYTES: usize = 132;
pub const VOLUME_SECTORS: u32 = 2048;
pub const GUARD_SECTORS: u32 = 8;
pub const WRITE_LIMIT: u32 = 512;
pub const FILE_BYTES: usize = (VOLUME_SECTORS + GUARD_SECTORS * 2) as usize * 512;
pub struct VolumePlan {
    capacity: u32,
    partition: u64,
    partition_sectors: u64,
    file: u64,
    rca: u16,
    table_crc: u32,
    index: u32,
    nonce: [u8; 16],
    guid: [u8; 16],
    preimage: [u8; 32],
}
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Format,
    Bounds,
    Binding,
}
fn long(data: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap())
}
fn small(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}
impl VolumePlan {
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        if data.len() != PLAN_BYTES
            || &data[..8] != b"OGVOLP01"
            || Crc32::digest(&data[..128]) != small(data, 128)
        {
            return Err(Error::Format);
        }
        let capacity = u32::try_from(long(data, 8)).map_err(|_| Error::Bounds)?;
        let rca = u16::try_from(small(data, 48)).map_err(|_| Error::Bounds)?;
        let p = Self {
            capacity,
            partition: long(data, 16),
            partition_sectors: long(data, 24),
            file: long(data, 32),
            rca,
            table_crc: small(data, 52),
            index: small(data, 60),
            nonce: data[64..80].try_into().unwrap(),
            guid: data[80..96].try_into().unwrap(),
            preimage: data[96..128].try_into().unwrap(),
        };
        let end = p
            .partition
            .checked_add(p.partition_sectors)
            .ok_or(Error::Bounds)?;
        let file_end = p
            .file
            .checked_add((FILE_BYTES / 512) as u64)
            .ok_or(Error::Bounds)?;
        if capacity <= 0x400000
            || p.partition < 34
            || end > u64::from(capacity) - 33
            || p.file <= p.partition
            || !p.file.is_multiple_of(8)
            || file_end > end
            || rca == 0
            || small(data, 40) != VOLUME_SECTORS
            || small(data, 44) != GUARD_SECTORS
            || small(data, 56) != WRITE_LIMIT
            || !(1..=128).contains(&p.index)
            || [p.nonce.as_slice(), p.guid.as_slice(), p.preimage.as_slice()]
                .iter()
                .any(|b| b.iter().all(|v| *v == 0))
        {
            return Err(Error::Bounds);
        }
        Ok(p)
    }
    pub fn capacity(&self) -> u32 {
        self.capacity
    }
    pub fn rca(&self) -> u16 {
        self.rca
    }
    pub fn file_lba(&self) -> u64 {
        self.file
    }
    pub fn first_lba(&self) -> u64 {
        self.file + u64::from(GUARD_SECTORS)
    }
    pub fn nonce(&self) -> &[u8; 16] {
        &self.nonce
    }
    pub fn preimage(&self) -> &[u8; 32] {
        &self.preimage
    }
    pub fn entry_index(&self) -> u32 {
        self.index
    }
    pub fn entry_sector(&self, h: Header) -> Result<u64, Error> {
        let (first, last) = h.usable();
        if h.entry_size() != 128
            || self.index > h.entry_count()
            || h.entry_crc() != self.table_crc
            || self.partition < first
            || self.partition + self.partition_sectors - 1 > last
        {
            return Err(Error::Binding);
        }
        Ok(h.entry_lba() + u64::from((self.index - 1) / 4))
    }
    pub fn check_entry(&self, h: Header, sector: &[u8; 512]) -> Result<(), Error> {
        self.entry_sector(h)?;
        let at = ((self.index - 1) % 4) as usize * 128;
        let entry = &sector[at..at + 128];
        if entry[..16].iter().all(|b| *b == 0)
            || entry[16..32] != self.guid
            || long(entry, 32) != self.partition
            || long(entry, 40) != self.partition + self.partition_sectors - 1
        {
            return Err(Error::Binding);
        }
        Ok(())
    }
    pub fn guard_byte(&self, offset: usize) -> u8 {
        self.nonce[offset % 16] ^ offset as u8 ^ (offset >> 5) as u8 ^ 0x5a
    }
}
