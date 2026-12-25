//! Immutable scope for a disposable file experiment. No I/O or write grant.
use crate::storage::{Crc32, Header};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Format,
    Bounds,
    Binding,
    Preimage,
}
pub struct Fixture {
    capacity: u32,
    first: u64,
    count: u64,
    file: u64,
    rca: u16,
    crc: u32,
    preimage_crc: [u32; 2],
    nonce: [u8; 16],
    guid: [u8; 16],
    index: u32,
}
fn long(data: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap())
}
fn small(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}
impl Fixture {
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        if data.len() != 104
            || &data[..8] != b"OGFIXP01"
            || Crc32::digest(&data[..100]) != small(data, 100)
        {
            return Err(Error::Format);
        }
        let capacity = u32::try_from(long(data, 8)).map_err(|_| Error::Bounds)?;
        let rca = u16::try_from(small(data, 48)).map_err(|_| Error::Bounds)?;
        let f = Self {
            capacity,
            first: long(data, 16),
            count: long(data, 24),
            file: long(data, 32),
            rca,
            crc: small(data, 52),
            preimage_crc: [small(data, 56), small(data, 60)],
            nonce: data[64..80].try_into().unwrap(),
            guid: data[80..96].try_into().unwrap(),
            index: small(data, 96),
        };
        let end = f.first.checked_add(f.count).ok_or(Error::Bounds)?;
        let file_end = f.file.checked_add(32).ok_or(Error::Bounds)?;
        if capacity <= 0x400000
            || rca == 0
            || f.first < 34
            || f.count < 32
            || end > u64::from(capacity) - 33
            || f.file < f.first + 8
            || file_end > end
            || !f.file.is_multiple_of(8)
            || small(data, 40) != 32
            || small(data, 44) != 8
            || !(1..=128).contains(&f.index)
            || f.nonce.iter().all(|b| *b == 0)
            || f.guid.iter().all(|b| *b == 0)
        {
            return Err(Error::Bounds);
        }
        for second in [false, true] {
            if Crc32::digest(&f.initial_sector(second)) != f.preimage_crc[usize::from(second)] {
                return Err(Error::Preimage);
            }
        }
        Ok(f)
    }
    pub fn capacity(&self) -> u32 {
        self.capacity
    }
    pub fn rca(&self) -> u16 {
        self.rca
    }
    pub fn first_write(&self) -> u64 {
        self.file + 8
    }
    pub fn second_write(&self) -> u64 {
        self.file + 9
    }
    pub fn table_crc(&self) -> u32 {
        self.crc
    }
    pub fn entry_index(&self) -> u32 {
        self.index
    }
    pub fn entry_sector(&self, header: Header) -> Result<u64, Error> {
        let (first, last) = header.usable();
        if header.entry_size() != 128
            || self.index > header.entry_count()
            || header.entry_crc() != self.crc
            || self.first < first
            || self.first + self.count - 1 > last
        {
            return Err(Error::Binding);
        }
        Ok(header.entry_lba() + u64::from((self.index - 1) / 4))
    }
    pub fn check_entry(&self, header: Header, bytes: &[u8; 512]) -> Result<(), Error> {
        self.entry_sector(header)?;
        let at = ((self.index - 1) % 4) as usize * 128;
        let entry = &bytes[at..at + 128];
        if entry[..16].iter().all(|b| *b == 0)
            || entry[16..32] != self.guid
            || long(entry, 32) != self.first
            || long(entry, 40) != self.first + self.count - 1
        {
            return Err(Error::Binding);
        }
        Ok(())
    }
    pub fn initial_sector(&self, second: bool) -> [u8; 512] {
        core::array::from_fn(|i| {
            let offset = 4096 + usize::from(second) * 512 + i;
            self.nonce[offset % 16] ^ offset as u8 ^ (offset >> 5) as u8 ^ 0x5a
        })
    }
    pub fn check_preimage(&self, second: bool, data: &[u8; 512]) -> Result<(), Error> {
        if *data == self.initial_sector(second) {
            Ok(())
        } else {
            Err(Error::Preimage)
        }
    }
}
