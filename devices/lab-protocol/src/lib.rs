//! Development-only, read-only USB control protocol for a frozen public report.
//! No DMA, allocator, addresses, command execution, flash or production service.
#![no_std]
#![forbid(unsafe_code)]

pub const MAX_REPORT: usize = 16_384;
pub const MAX_CHUNK: usize = 512;
pub const PACKET: usize = 64;
pub const INFO_REQUEST: u8 = 0x50;
pub const REPORT_REQUEST: u8 = 0x51;
// pid.codes test ID: private development only. NOT unique or valid for shipping.
pub const VID: u16 = 0x1209;
pub const PID: u16 = 0x0001;
const DEVICE: [u8; 18] = [18, 1, 0, 2, 0, 0, 0, 64, 9, 18, 1, 0, 0, 1, 1, 2, 3, 1];
const CONFIG: [u8; 18] = [9, 2, 18, 0, 1, 1, 0, 0xc0, 0, 9, 4, 0, 0, 0, 0xff, 0, 0, 0];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Setup {
    pub kind: u8,
    pub request: u8,
    pub value: u16,
    pub index: u16,
    pub length: u16,
}
impl From<[u8; 8]> for Setup {
    fn from(b: [u8; 8]) -> Self {
        Self {
            kind: b[0],
            request: b[1],
            value: u16::from_le_bytes([b[2], b[3]]),
            index: u16::from_le_bytes([b[4], b[5]]),
            length: u16::from_le_bytes([b[6], b[7]]),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Data,
    Status,
    Stall,
}
#[derive(Clone, Copy)]
enum Pending {
    None,
    Address(u8),
    Configuration(u8),
}
#[derive(Clone, Copy)]
enum Source {
    Small,
    Report(usize),
}

pub struct Device<'a> {
    report: &'a [u8],
    session: [u8; 16],
    info: [u8; 32],
    small: [u8; 66],
    source: Source,
    offset: usize,
    length: usize,
    zlp: bool,
    pending: Pending,
    address: u8,
    configuration: u8,
}
impl<'a> Device<'a> {
    pub fn new(report: &'a [u8], session: [u8; 16]) -> Option<Self> {
        if report.is_empty() || report.len() > MAX_REPORT || session == [0; 16] {
            return None;
        }
        let mut info = [0; 32];
        info[..8].copy_from_slice(b"OGENLAB1");
        info[8..12].copy_from_slice(&(report.len() as u32).to_le_bytes());
        info[12..16].copy_from_slice(&crc32(report).to_le_bytes());
        info[16..].copy_from_slice(&session);
        Some(Self {
            report,
            session,
            info,
            small: [0; 66],
            source: Source::Small,
            offset: 0,
            length: 0,
            zlp: false,
            pending: Pending::None,
            address: 0,
            configuration: 0,
        })
    }
    pub fn reset(&mut self) {
        self.abort();
        self.address = 0;
        self.configuration = 0;
    }
    pub fn abort(&mut self) {
        self.pending = Pending::None;
        self.offset = 0;
        self.length = 0;
        self.zlp = false;
        self.small.fill(0);
    }
    pub fn address(&self) -> u8 {
        self.address
    }
    /// Apply state only after the control status stage completed on the wire.
    pub fn status_complete(&mut self) {
        match self.pending {
            Pending::Address(v) => {
                self.address = v;
                self.configuration = 0;
            }
            Pending::Configuration(v) => self.configuration = v,
            Pending::None => (),
        }
        self.pending = Pending::None;
    }
    fn small(&mut self, bytes: &[u8], request: u16) -> Action {
        self.small[..bytes.len()].copy_from_slice(bytes);
        self.data(Source::Small, bytes.len(), request)
    }
    fn data(&mut self, source: Source, available: usize, requested: u16) -> Action {
        self.source = source;
        self.length = available.min(usize::from(requested));
        self.zlp = self.length < usize::from(requested) && self.length.is_multiple_of(PACKET);
        if requested == 0 {
            Action::Status
        } else {
            Action::Data
        }
    }
    fn string(&mut self, bytes: &[u8], requested: u16) -> Action {
        self.small[0] = (bytes.len() * 2 + 2) as u8;
        self.small[1] = 3;
        for (i, b) in bytes.iter().enumerate() {
            self.small[2 + i * 2] = *b;
        }
        self.data(Source::Small, bytes.len() * 2 + 2, requested)
    }
    pub fn setup(&mut self, s: Setup) -> Action {
        self.abort();
        match (s.kind, s.request, s.value, s.index, s.length) {
            (0x80, 6, 0x100, 0, n) => self.small(&DEVICE, n),
            (0x80, 6, 0x200, 0, n) => self.small(&CONFIG, n),
            (0x80, 6, 0x300, 0, n) => self.small(&[4, 3, 9, 4], n),
            (0x80, 6, 0x301, 0x409, n) => self.string(b"OGEN", n),
            (0x80, 6, 0x302, 0x409, n) => self.string(b"OGEN Device Lab", n),
            (0x80, 6, 0x303, 0x409, n) => {
                let mut text = [0; 32];
                for (i, b) in self.session.iter().enumerate() {
                    text[i * 2] = b"0123456789abcdef"[usize::from(b >> 4)];
                    text[i * 2 + 1] = b"0123456789abcdef"[usize::from(b & 15)];
                }
                self.string(&text, n)
            }
            (0, 5, v @ 0..=127, 0, 0) if self.configuration == 0 => {
                self.pending = Pending::Address(v as u8);
                Action::Status
            }
            (0, 9, v @ 0..=1, 0, 0) if self.address != 0 => {
                self.pending = Pending::Configuration(v as u8);
                Action::Status
            }
            (0x80, 8, 0, 0, 1) if self.address != 0 => self.small(&[self.configuration], 1),
            (0x80, 0, 0, 0, 2) => self.small(&[1, 0], 2), // self-powered, no wake
            (0x81, 0, 0, 0, 2) if self.configuration == 1 => self.small(&[0, 0], 2),
            (0x82, 0, 0, 0 | 0x80, 2) => self.small(&[0, 0], 2),
            (0x81, 10, 0, 0, 1) if self.configuration == 1 => self.small(&[0], 1),
            (1, 11, 0, 0, 0) if self.configuration == 1 => Action::Status,
            (0xc0, INFO_REQUEST, 0, 0, 32) if self.configuration == 1 => {
                let info = self.info;
                self.small(&info, 32)
            }
            (0xc0, REPORT_REQUEST, offset, 0, n @ 1..=512) if self.configuration == 1 => {
                let offset = usize::from(offset);
                if offset
                    .checked_add(usize::from(n))
                    .is_none_or(|end| end > self.report.len())
                {
                    Action::Stall
                } else {
                    self.data(Source::Report(offset), usize::from(n), n)
                }
            }
            _ => Action::Stall,
        }
    }
    /// One bounded packet per poll. Final short/ZLP handling stays transport-neutral.
    pub fn packet(&mut self, out: &mut [u8; PACKET]) -> Option<(usize, bool)> {
        if self.offset == self.length {
            if !self.zlp {
                return None;
            }
            self.zlp = false;
            return Some((0, true));
        }
        let count = (self.length - self.offset).min(PACKET);
        let input = match self.source {
            Source::Small => &self.small[..],
            Source::Report(start) => &self.report[start..],
        };
        out[..count].copy_from_slice(&input[self.offset..self.offset + count]);
        self.offset += count;
        Some((count, self.offset == self.length && !self.zlp))
    }
}

pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}
