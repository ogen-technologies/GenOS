//! Bounded, allocation-free GPT diagnostics, independent of a storage driver.
//! UEFI 2.11 chapter 5 defines the wire format. CRC detects corruption; these
//! checks never authenticate hardware, grant volume ownership or authorize I/O.
//! https://uefi.org/specs/UEFI/2.11/05_GUID_Partition_Table_Format.html

pub const SECTOR_BYTES: usize = 512;
pub const MAX_ENTRIES: usize = 128;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskIdentity {
    RequireGuid,
    /// Read-only diagnostics of legacy firmware; never an identity for a volume.
    ObserveMissingGuid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Error {
    Signature = 1,
    HeaderCrc,
    Unsupported,
    Bounds,
    Entry,
    Overlap,
    DuplicateGuid,
    Incomplete,
    EntriesCrc,
    Failed,
    Mirror,
}

pub struct Crc32(u32);
impl Default for Crc32 {
    fn default() -> Self {
        Self(u32::MAX)
    }
}
impl Crc32 {
    pub fn update(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u32::from(byte);
            for _ in 0..8 {
                self.0 = (self.0 >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(self.0 & 1));
            }
        }
    }
    pub fn value(&self) -> u32 {
        !self.0
    }
    pub fn digest(bytes: &[u8]) -> u32 {
        let mut crc = Self::default();
        crc.update(bytes);
        crc.value()
    }
}
fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}
fn long(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

pub fn protective_mbr(bytes: &[u8; SECTOR_BYTES], sectors: u64) -> bool {
    if sectors < 68 || bytes[510..] != [0x55, 0xaa] {
        return false;
    }
    let mut protective = 0;
    for entry in bytes[446..510].chunks_exact(16) {
        if entry.iter().all(|&byte| byte == 0) {
            continue;
        }
        if entry[0] != 0
            || entry[4] != 0xee
            || word(entry, 8) != 1
            || u64::from(word(entry, 12)) != (sectors - 1).min(u64::from(u32::MAX))
        {
            return false;
        }
        protective += 1;
    }
    protective == 1
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    current: u64,
    alternate: u64,
    first: u64,
    last: u64,
    entries: u64,
    count: u32,
    size: u32,
    crc: u32,
    guid: [u8; 16],
}
impl Header {
    pub fn parse(bytes: &[u8; SECTOR_BYTES], sectors: u64, expected: u64) -> Result<Self, Error> {
        Self::parse_with_identity(bytes, sectors, expected, DiskIdentity::RequireGuid)
    }
    pub fn parse_with_identity(
        bytes: &[u8; SECTOR_BYTES],
        sectors: u64,
        expected: u64,
        identity: DiskIdentity,
    ) -> Result<Self, Error> {
        if bytes[..8] != *b"EFI PART" {
            return Err(Error::Signature);
        }
        let size = word(bytes, 12) as usize;
        if word(bytes, 8) != 0x10000
            || !(92..=SECTOR_BYTES).contains(&size)
            || word(bytes, 20) != 0
            || bytes[92..].iter().any(|&b| b != 0)
        {
            return Err(Error::Unsupported);
        }
        let mut crc = Crc32::default();
        crc.update(&bytes[..16]);
        crc.update(&[0; 4]);
        crc.update(&bytes[20..size]);
        if crc.value() != word(bytes, 16) {
            return Err(Error::HeaderCrc);
        }
        let value = Self {
            current: long(bytes, 24),
            alternate: long(bytes, 32),
            first: long(bytes, 40),
            last: long(bytes, 48),
            entries: long(bytes, 72),
            count: word(bytes, 80),
            size: word(bytes, 84),
            crc: word(bytes, 88),
            guid: bytes[56..72].try_into().unwrap(),
        };
        if sectors < 68
            || !matches!(value.size, 128 | 256 | 512)
            || value.count == 0
            || value.count as usize > MAX_ENTRIES
            || (identity == DiskIdentity::RequireGuid && value.guid.iter().all(|&b| b == 0))
        {
            return Err(Error::Unsupported);
        }
        if ![1, sectors - 1].contains(&expected)
            || value.current != expected
            || value.alternate != (if expected == 1 { sectors - 1 } else { 1 })
            || value.first < 34
            || value.first > value.last
            || value.last >= sectors - 1
        {
            return Err(Error::Bounds);
        }
        let end = value
            .entries
            .checked_add(value.array_sectors())
            .ok_or(Error::Bounds)?;
        if (expected == 1 && (value.entries < 2 || end > value.first))
            || (expected != 1 && (value.entries <= value.last || end > expected))
        {
            return Err(Error::Bounds);
        }
        Ok(value)
    }
    pub fn entry_lba(&self) -> u64 {
        self.entries
    }
    pub fn entry_count(&self) -> u32 {
        self.count
    }
    pub fn entry_size(&self) -> u32 {
        self.size
    }
    pub fn entry_crc(&self) -> u32 {
        self.crc
    }
    pub fn usable(&self) -> (u64, u64) {
        (self.first, self.last)
    }
    pub fn array_sectors(&self) -> u64 {
        (u64::from(self.count) * u64::from(self.size)).div_ceil(512)
    }
    pub fn guid_crc(&self) -> u32 {
        Crc32::digest(&self.guid)
    }
    pub fn disk_guid_present(&self) -> bool {
        self.guid.iter().any(|&b| b != 0)
    }
    pub fn matches_mirror(&self, other: &Self) -> bool {
        self.current == other.alternate
            && self.alternate == other.current
            && (
                self.first, self.last, self.count, self.size, self.crc, self.guid,
            ) == (
                other.first,
                other.last,
                other.count,
                other.size,
                other.crc,
                other.guid,
            )
    }
}

#[derive(Clone, Copy)]
struct Partition {
    first: u64,
    last: u64,
    guid: [u8; 16],
}
impl Partition {
    const EMPTY: Self = Self {
        first: 0,
        last: 0,
        guid: [0; 16],
    };
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableSummary {
    pub used: u16,
    pub crc32: u32,
}
pub struct Table {
    header: Header,
    remaining: usize,
    crc: Crc32,
    partitions: [Partition; MAX_ENTRIES],
    used: usize,
    failed: bool,
}
impl Table {
    pub fn new(header: Header) -> Self {
        Self {
            header,
            remaining: header.count as usize * header.size as usize,
            crc: Crc32::default(),
            partitions: [Partition::EMPTY; MAX_ENTRIES],
            used: 0,
            failed: false,
        }
    }
    pub fn push(&mut self, sector: &[u8; SECTOR_BYTES]) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Failed);
        }
        let result = self.accept(sector);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    fn accept(&mut self, sector: &[u8; SECTOR_BYTES]) -> Result<(), Error> {
        if self.remaining == 0 {
            return Err(Error::Bounds);
        }
        let bytes = &sector[..self.remaining.min(SECTOR_BYTES)];
        self.crc.update(bytes);
        for entry in bytes.chunks_exact(self.header.size as usize) {
            if entry[..16].iter().all(|&b| b == 0) {
                continue;
            }
            let part = Partition {
                first: long(entry, 32),
                last: long(entry, 40),
                guid: entry[16..32].try_into().unwrap(),
            };
            if part.first < self.header.first
                || part.last > self.header.last
                || part.first > part.last
                || part.guid.iter().all(|&b| b == 0)
            {
                return Err(Error::Entry);
            }
            for previous in &self.partitions[..self.used] {
                if previous.guid == part.guid {
                    return Err(Error::DuplicateGuid);
                }
                if previous.first <= part.last && part.first <= previous.last {
                    return Err(Error::Overlap);
                }
            }
            self.partitions[self.used] = part;
            self.used += 1;
        }
        self.remaining -= bytes.len();
        Ok(())
    }
    pub fn finish(&self) -> Result<TableSummary, Error> {
        if self.failed {
            return Err(Error::Failed);
        }
        if self.remaining != 0 {
            return Err(Error::Incomplete);
        }
        if self.crc.value() != self.header.crc {
            return Err(Error::EntriesCrc);
        }
        Ok(TableSummary {
            used: self.used as u16,
            crc32: self.crc.value(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Stage(u8),
    Mbr {
        crc: u32,
        valid: bool,
    },
    Header {
        backup: bool,
        lba: u64,
        crc: u32,
        valid: bool,
    },
    Headers {
        primary: Header,
        backup: Header,
    },
    Table {
        backup: bool,
        summary: TableSummary,
        blocks: u64,
    },
}
#[derive(Debug, PartialEq, Eq)]
pub enum LayoutError<E> {
    Read(E),
    Format(Error),
}
fn read_table<E>(
    header: Header,
    read: &mut impl FnMut(u64, &mut [u8; 512]) -> Result<(), E>,
) -> Result<TableSummary, LayoutError<E>> {
    let mut table = Table::new(header);
    let mut bytes = [0; 512];
    for index in 0..header.array_sectors() {
        read(header.entry_lba() + index, &mut bytes).map_err(LayoutError::Read)?;
        table.push(&bytes).map_err(LayoutError::Format)?;
    }
    bytes.fill(0);
    table.finish().map_err(LayoutError::Format)
}

/// Complete read-only GPT measurement. The caller supplies bounded reads and
/// observes milestones. Nothing in this protocol can issue or authorize writes.
pub fn verify_layout<E>(
    sectors: u64,
    read: impl FnMut(u64, &mut [u8; 512]) -> Result<(), E>,
    observe: impl FnMut(Event),
) -> Result<(), LayoutError<E>> {
    verify_layout_with_identity(sectors, DiskIdentity::RequireGuid, read, observe)
}
pub fn verify_layout_with_identity<E>(
    sectors: u64,
    identity: DiskIdentity,
    mut read: impl FnMut(u64, &mut [u8; 512]) -> Result<(), E>,
    mut observe: impl FnMut(Event),
) -> Result<(), LayoutError<E>> {
    if sectors < 68 {
        return Err(LayoutError::Format(Error::Bounds));
    }
    let mut bytes = [0; 512];
    observe(Event::Stage(1));
    read(0, &mut bytes).map_err(LayoutError::Read)?;
    let valid = protective_mbr(&bytes, sectors);
    observe(Event::Mbr {
        crc: Crc32::digest(&bytes),
        valid,
    });
    if !valid {
        return Err(LayoutError::Format(Error::Signature));
    }
    observe(Event::Stage(2));
    read(1, &mut bytes).map_err(LayoutError::Read)?;
    let primary = Header::parse_with_identity(&bytes, sectors, 1, identity);
    observe(Event::Header {
        backup: false,
        lba: 1,
        crc: Crc32::digest(&bytes),
        valid: primary.is_ok(),
    });
    let primary = primary.map_err(LayoutError::Format)?;
    observe(Event::Stage(3));
    let last = sectors - 1;
    read(last, &mut bytes).map_err(LayoutError::Read)?;
    let backup = Header::parse_with_identity(&bytes, sectors, last, identity);
    observe(Event::Header {
        backup: true,
        lba: last,
        crc: Crc32::digest(&bytes),
        valid: backup.is_ok(),
    });
    let backup = backup.map_err(LayoutError::Format)?;
    bytes.fill(0);
    if !primary.matches_mirror(&backup) {
        return Err(LayoutError::Format(Error::Mirror));
    }
    observe(Event::Headers { primary, backup });
    observe(Event::Stage(4));
    let p = read_table(primary, &mut read)?;
    observe(Event::Table {
        backup: false,
        summary: p,
        blocks: primary.array_sectors(),
    });
    observe(Event::Stage(5));
    let b = read_table(backup, &mut read)?;
    observe(Event::Table {
        backup: true,
        summary: b,
        blocks: backup.array_sectors(),
    });
    if p != b {
        return Err(LayoutError::Format(Error::Mirror));
    }
    observe(Event::Stage(6));
    Ok(())
}
