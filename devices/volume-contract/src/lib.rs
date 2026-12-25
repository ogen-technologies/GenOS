//! Portable ownership geometry for a dedicated OGEN system volume. No MMIO,
//! allocation, discovery or write grant. The trusted installer/BSP must prove
//! exclusive ownership independently before using this descriptor.
#![no_std]
#![forbid(unsafe_code)]
#[cfg(feature = "factory")]
extern crate alloc;
#[cfg(feature = "factory")]
pub mod factory;
pub const DESCRIPTOR_BYTES: usize = 128;
pub const ANCHOR_BYTES: usize = 4096;
pub const SECTOR_BYTES: usize = 512;
pub const ANCHOR_SECTORS: u64 = (ANCHOR_BYTES / SECTOR_BYTES) as u64;
const MIN_DATA_SECTORS: u64 = 2048;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Partition {
    pub index: u32,
    pub first: u64,
    pub sectors: u64,
    pub guid: [u8; 16],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataRange {
    pub first: u64,
    pub sectors: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Format,
    Integrity,
    Bounds,
    Identity,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Descriptor {
    capacity: u64,
    partition: Partition,
    data: DataRange,
    installation: [u8; 16],
}
fn long(data: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap())
}
impl Descriptor {
    pub fn new(capacity: u64, partition: Partition, installation: [u8; 16]) -> Result<Self, Error> {
        let end = partition
            .first
            .checked_add(partition.sectors)
            .ok_or(Error::Bounds)?;
        let count = partition
            .sectors
            .checked_sub(ANCHOR_SECTORS)
            .ok_or(Error::Bounds)?
            & !7;
        if capacity < 68
            || partition.first < 34
            || !partition.first.is_multiple_of(8)
            || end > capacity - 33
            || count < MIN_DATA_SECTORS
            || !(1..=128).contains(&partition.index)
            || partition.guid.iter().all(|b| *b == 0)
            || installation.iter().all(|b| *b == 0)
        {
            return Err(Error::Bounds);
        }
        let data = DataRange {
            first: partition.first + ANCHOR_SECTORS,
            sectors: count,
        };
        Ok(Self {
            capacity,
            partition,
            data,
            installation,
        })
    }
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() != DESCRIPTOR_BYTES
            || &bytes[..8] != b"OGENVOL1"
            || u16::from_le_bytes(bytes[8..10].try_into().unwrap()) != 1
            || u16::from_le_bytes(bytes[10..12].try_into().unwrap()) != ANCHOR_BYTES as u16
            || u16::from_le_bytes(bytes[12..14].try_into().unwrap()) != SECTOR_BYTES as u16
            || u16::from_le_bytes(bytes[14..16].try_into().unwrap()) != 1
            || bytes[60..64] != [0; 4]
        {
            return Err(Error::Format);
        }
        if gen_crypto::digest(&bytes[..96]) != bytes[96..128] {
            return Err(Error::Integrity);
        }
        let partition = Partition {
            index: u32::from_le_bytes(bytes[56..60].try_into().unwrap()),
            first: long(bytes, 24),
            sectors: long(bytes, 32),
            guid: bytes[64..80].try_into().unwrap(),
        };
        let result = Self::new(
            long(bytes, 16),
            partition,
            bytes[80..96].try_into().unwrap(),
        )?;
        if result.data
            != (DataRange {
                first: long(bytes, 40),
                sectors: long(bytes, 48),
            })
        {
            return Err(Error::Bounds);
        }
        Ok(result)
    }
    pub fn encode(&self) -> [u8; DESCRIPTOR_BYTES] {
        let mut out = [0; DESCRIPTOR_BYTES];
        out[..8].copy_from_slice(b"OGENVOL1");
        for (at, v) in [
            (8, 1u16),
            (10, ANCHOR_BYTES as u16),
            (12, SECTOR_BYTES as u16),
            (14, 1),
        ] {
            out[at..at + 2].copy_from_slice(&v.to_le_bytes());
        }
        for (at, v) in [
            (16, self.capacity),
            (24, self.partition.first),
            (32, self.partition.sectors),
            (40, self.data.first),
            (48, self.data.sectors),
        ] {
            out[at..at + 8].copy_from_slice(&v.to_le_bytes());
        }
        out[56..60].copy_from_slice(&self.partition.index.to_le_bytes());
        out[64..80].copy_from_slice(&self.partition.guid);
        out[80..96].copy_from_slice(&self.installation);
        let digest = gen_crypto::digest(&out[..96]);
        out[96..].copy_from_slice(&digest);
        out
    }
    pub fn capacity(&self) -> u64 {
        self.capacity
    }
    pub fn partition(&self) -> Partition {
        self.partition
    }
    pub fn data(&self) -> DataRange {
        self.data
    }
    /// Geometry must come from a separately verified live partition table.
    /// An advertised product name, mounted path or this packet alone is not
    /// evidence of device identity or ownership.
    pub fn bind(&self, capacity: u64, partition: Partition) -> Result<DataRange, Error> {
        if self.capacity != capacity || self.partition != partition {
            return Err(Error::Identity);
        }
        Ok(self.data)
    }
    pub fn anchor_sector(&self, index: u64) -> Result<[u8; SECTOR_BYTES], Error> {
        if index >= ANCHOR_SECTORS {
            return Err(Error::Bounds);
        }
        let mut out = [0; SECTOR_BYTES];
        if index == 0 {
            out[..DESCRIPTOR_BYTES].copy_from_slice(&self.encode());
        }
        Ok(out)
    }
    pub fn verify_anchor_sector(
        &self,
        index: u64,
        bytes: &[u8; SECTOR_BYTES],
    ) -> Result<(), Error> {
        if *bytes != self.anchor_sector(index)? {
            return Err(Error::Identity);
        }
        Ok(())
    }
}
