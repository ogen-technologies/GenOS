//! Version 1: bounded ELF images and a small, numeric EL0 service interface.
//! No admin operation or caller identity is accepted through this ABI.
#![no_std]
#![forbid(unsafe_code)]

pub const PAGE_SIZE: usize = 4096;
pub const IMAGE_BASE: usize = 0x5000_0000;
pub const IMAGE_SIZE: usize = 64 * 1024;
pub const IMAGE_PAGES: usize = IMAGE_SIZE / PAGE_SIZE;
pub const STACK_BASE: usize = IMAGE_BASE + 0x20000;
pub const STACK_SIZE: usize = 16 * 1024;
pub const STACK_TOP: usize = STACK_BASE + STACK_SIZE;
pub const READ: u8 = 4;
pub const WRITE: u8 = 2;
pub const EXECUTE: u8 = 1;

pub mod syscall {
    pub const EXIT: u64 = 0;
    pub const UPTIME: u64 = 1;
    pub const RESOURCE: u64 = 2;
    pub const NOTE_WRITE: u64 = 3;
    pub const NOTE_READ: u64 = 4;
    pub const SHARE_NOTE: u64 = 5;
    pub const INBOX_READ: u64 = 6;
    pub const WIDGET_PUBLISH: u64 = 7;
    pub const SCENE_PUBLISH: u64 = 8;
    pub const EVENT_READ: u64 = 9;
    pub const PRIVATE_READ: u64 = 10;
    pub const PRIVATE_WRITE: u64 = 11;
    pub const FIELD_PUBLISH: u64 = 12;
    pub const SYSTEM_CONTEXT: u64 = 13;
    pub const ACTION_DISCOVER: u64 = 14;
    pub const ACTION_PROPOSE: u64 = 15;
    pub const ACTION_COMPLETE: u64 = 16;
    pub const ACTION_CANCEL: u64 = 17;
    pub const TELEPHONY_SUBMIT: u64 = 18;
    pub const SYSTEM_CONTEXT_V2: u64 = 19;
    pub const TELEPHONY_PENDING: u64 = 20;
    pub const TELEPHONY_INTENT: u64 = 21;
    pub const TELEPHONY_SUBMIT_INTENT: u64 = 22;
    pub const TELEPHONY_INTENT_STATUS: u64 = 23;
    pub const TELEPHONY_CANCEL_INTENT: u64 = 24;
    pub const NOTIFICATION_COMMAND: u64 = 25;
    /// Public content metrics from the current invocation, no service or I/O.
    pub const VIEWPORT_METRICS: u64 = 26;
    pub const SCROLL_OFFSET: u64 = 27;
    pub const SHARED_READ: u64 = 28;
    pub const SCENE_BEGIN: u64 = 32;
    pub const SCENE_SEGMENT: u64 = 33;
    pub const SCENE_COMMIT: u64 = 34;
    pub const SCENE_ABORT: u64 = 35;
    pub const EACCOUNT: i64 = -1001;
    pub const EACCES: i64 = -13;
    pub const ENOENT: i64 = -2;
    pub const EIO: i64 = -5;
    pub const EFAULT: i64 = -14;
    pub const ENODEV: i64 = -19;
    pub const EINVAL: i64 = -22;
    pub const ENOSYS: i64 = -38;
    pub const EBUSY: i64 = -16;
    pub const ESTALE: i64 = -116;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ElfError {
    Header,
    ProgramHeaders,
    Segment,
    Permissions,
    Overlap,
    Entry,
}

/// Expected executable ISA, supplied by the admitted runtime/BSP. Parsing a
/// header never grants permission to execute an image for another machine.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Architecture {
    Aarch64,
    X86_64,
}
impl Architecture {
    pub const fn machine(self) -> u64 {
        match self {
            Self::Aarch64 => 183,
            Self::X86_64 => 62,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Segment {
    pub offset: usize,
    pub address: usize,
    pub file_size: usize,
    pub memory_size: usize,
}
impl Segment {
    const EMPTY: Self = Self {
        offset: 0,
        address: 0,
        file_size: 0,
        memory_size: 0,
    };
}

#[derive(Debug)]
pub struct Image {
    pub entry: usize,
    pub pages: [u8; IMAGE_PAGES],
    segments: [Segment; 8],
    count: usize,
}

fn word(data: &[u8], offset: usize, size: usize) -> Result<u64, ElfError> {
    let bytes = data
        .get(offset..offset.checked_add(size).ok_or(ElfError::Header)?)
        .ok_or(ElfError::Header)?;
    let mut result = 0;
    for (i, byte) in bytes.iter().enumerate() {
        result |= (*byte as u64) << (i * 8);
    }
    Ok(result)
}
fn number(data: &[u8], offset: usize) -> Result<usize, ElfError> {
    usize::try_from(word(data, offset, 8)?).map_err(|_| ElfError::Segment)
}

impl Image {
    pub fn parse(data: &[u8]) -> Result<Self, ElfError> {
        Self::parse_for(data, Architecture::Aarch64)
    }
    pub fn parse_for(data: &[u8], architecture: Architecture) -> Result<Self, ElfError> {
        if data.len() < 64
            || data.len() > 1024 * 1024
            || data[..7] != *b"\x7fELF\x02\x01\x01"
            || word(data, 16, 2)? != 2
            || word(data, 18, 2)? != architecture.machine()
            || word(data, 20, 4)? != 1
            || word(data, 52, 2)? != 64
        {
            return Err(ElfError::Header);
        }
        let headers = number(data, 32)?;
        let count = word(data, 56, 2)? as usize;
        if word(data, 54, 2)? != 56
            || count == 0
            || count > 8
            || headers < 64
            || headers
                .checked_add(count * 56)
                .is_none_or(|end| end > data.len())
        {
            return Err(ElfError::ProgramHeaders);
        }
        let mut image = Self {
            entry: number(data, 24)?,
            pages: [0; IMAGE_PAGES],
            segments: [Segment::EMPTY; 8],
            count: 0,
        };
        for i in 0..count {
            let at = headers + i * 56;
            if word(data, at, 4)? != 1 {
                return Err(ElfError::ProgramHeaders);
            }
            let flags = word(data, at + 4, 4)?;
            if ![4, 5, 6].contains(&flags) {
                return Err(ElfError::Permissions);
            }
            let segment = Segment {
                offset: number(data, at + 8)?,
                address: number(data, at + 16)?,
                file_size: number(data, at + 32)?,
                memory_size: number(data, at + 40)?,
            };
            if segment.memory_size == 0
                || segment.file_size > segment.memory_size
                || segment.address < IMAGE_BASE
                || !segment.address.is_multiple_of(PAGE_SIZE)
                || !segment.offset.is_multiple_of(PAGE_SIZE)
                || number(data, at + 24)? != segment.address
                || number(data, at + 48)? != PAGE_SIZE
                || segment
                    .address
                    .checked_add(segment.memory_size)
                    .is_none_or(|end| end > IMAGE_BASE + IMAGE_SIZE)
                || segment
                    .offset
                    .checked_add(segment.file_size)
                    .is_none_or(|end| end > data.len())
            {
                return Err(ElfError::Segment);
            }
            let first = (segment.address - IMAGE_BASE) / PAGE_SIZE;
            let end = first + segment.memory_size.div_ceil(PAGE_SIZE);
            for permission in &mut image.pages[first..end] {
                if *permission != 0 {
                    return Err(ElfError::Overlap);
                }
                *permission = flags as u8;
            }
            image.segments[image.count] = segment;
            image.count += 1;
        }
        // Require the entry to point into actual executable file bytes, not padding/BSS.
        if (architecture == Architecture::Aarch64 && !image.entry.is_multiple_of(4))
            || !image.segments().iter().any(|s| {
                image.entry >= s.address
                    && image.entry < s.address + s.file_size
                    && image.pages[(s.address - IMAGE_BASE) / PAGE_SIZE] & EXECUTE != 0
            })
        {
            return Err(ElfError::Entry);
        }
        Ok(image)
    }

    pub fn segments(&self) -> &[Segment] {
        &self.segments[..self.count]
    }

    /// Validate every page before any kernel copy. Overflow, holes, kernel
    /// pointers, stack guards and writes to code/rodata all fail closed.
    pub fn permits(&self, address: usize, length: usize, write: bool) -> bool {
        let Some(end) = address.checked_add(length) else {
            return false;
        };
        if length == 0 {
            return false;
        }
        if address >= STACK_BASE && end <= STACK_TOP {
            return true;
        }
        if address < IMAGE_BASE || end > IMAGE_BASE + IMAGE_SIZE {
            return false;
        }
        let first = (address - IMAGE_BASE) / PAGE_SIZE;
        let last = (end - 1 - IMAGE_BASE) / PAGE_SIZE;
        let required = if write { READ | WRITE } else { READ };
        self.pages[first..=last]
            .iter()
            .all(|p| p & required == required)
    }
}
