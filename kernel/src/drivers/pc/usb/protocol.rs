//! Bounded USB wire contracts. No DMA, MMIO, allocation or OS dependencies.
//! USB 2.0 ch9/ch11, HID1.11 appendices B/F, BOT1.0 and SBC commands.
pub const INTERFACES: usize = 8;
pub const ENDPOINTS: usize = 3;
pub const CONFIGURATION_BYTES: usize = 4096;
pub const TRANSFER_BYTES: usize = 16384;
pub const VOLUME_MAGIC: [u8; 16] = *b"OGENUSB-VOLUME01";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    Unsupported,
    Limit,
    Transport,
    Command,
}
pub type Result<T> = core::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Speed {
    Full = 1,
    Low = 2,
    High = 3,
    Super = 4,
}
impl Speed {
    pub fn from_id(id: u8) -> Result<Self> {
        match id {
            1 => Ok(Self::Full),
            2 => Ok(Self::Low),
            3 => Ok(Self::High),
            4 => Ok(Self::Super),
            _ => Err(Error::Unsupported),
        }
    }
    pub const fn control_packet(self) -> u16 {
        match self {
            Self::High => 64,
            Self::Super => 512,
            _ => 8,
        }
    }
    pub fn packet(self, encoded: u8) -> Result<u16> {
        let n = if self == Self::Super {
            if encoded != 9 {
                return Err(Error::Invalid);
            }
            512
        } else {
            u16::from(encoded)
        };
        if !matches!(n, 8 | 16 | 32 | 64 | 512)
            || (self == Self::Low && n != 8)
            || (self == Self::High && n != 64)
        {
            return Err(Error::Invalid);
        }
        Ok(n)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Endpoint {
    pub address: u8,
    pub kind: u8,
    pub packet: u16,
    pub interval: u8,
    pub burst: u8,
}
impl Endpoint {
    pub const EMPTY: Self = Self {
        address: 0,
        kind: 0,
        packet: 0,
        interval: 0,
        burst: 0,
    };
    pub const fn dci(self) -> u8 {
        (self.address & 15) * 2 + ((self.address >> 7) & 1)
    }
    pub const fn input(self) -> bool {
        self.address & 128 != 0
    }
    pub fn xhci_interval(self, speed: Speed) -> Result<u8> {
        if self.kind != 3 {
            return Ok(0);
        }
        if self.interval == 0 {
            return Err(Error::Invalid);
        }
        if matches!(speed, Speed::High | Speed::Super) {
            if self.interval > 16 {
                return Err(Error::Invalid);
            }
            Ok(self.interval - 1)
        } else {
            Ok((15 - (u16::from(self.interval) * 8).leading_zeros()) as u8)
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Class {
    None,
    Keyboard,
    Mouse,
    Hub,
    Storage,
}
#[derive(Clone, Copy, Debug)]
pub struct Interface {
    pub number: u8,
    pub class: Class,
    pub count: usize,
    pub endpoints: [Endpoint; ENDPOINTS],
}
impl Interface {
    pub const EMPTY: Self = Self {
        number: 0,
        class: Class::None,
        count: 0,
        endpoints: [Endpoint::EMPTY; ENDPOINTS],
    };
}
#[derive(Clone, Copy, Debug)]
pub struct Configuration {
    pub value: u8,
    pub count: usize,
    pub interfaces: [Interface; INTERFACES],
}

pub fn configuration(bytes: &[u8], speed: Speed) -> Result<Configuration> {
    if bytes.len() < 9 || bytes[0] != 9 || bytes[1] != 2 {
        return Err(Error::Invalid);
    }
    let length = usize::from(u16::from_le_bytes([bytes[2], bytes[3]]));
    if length != bytes.len() || length > CONFIGURATION_BYTES || bytes[5] == 0 || bytes[4] == 0 {
        return Err(Error::Invalid);
    }
    let mut out = Configuration {
        value: bytes[5],
        count: 0,
        interfaces: [Interface::EMPTY; INTERFACES],
    };
    let mut current: Option<usize> = None;
    let mut offset = 9;
    let mut expected = 0;
    let mut seen = 0u32;
    let mut companions = [0u32; INTERFACES];
    let mut last_type = 0;
    while offset < length {
        if length - offset < 2 {
            return Err(Error::Invalid);
        }
        let n = usize::from(bytes[offset]);
        if n < 2 || n > length - offset {
            return Err(Error::Invalid);
        }
        let d = &bytes[offset..offset + n];
        match d[1] {
            4 => {
                if n < 9 {
                    return Err(Error::Invalid);
                }
                if let Some(i) = current
                    && out.interfaces[i].count != expected
                {
                    return Err(Error::Invalid);
                }
                current = None;
                expected = 0;
                if d[3] == 0 {
                    if d[2] >= 32 || seen & (1 << d[2]) != 0 {
                        return Err(Error::Invalid);
                    }
                    seen |= 1 << d[2];
                    let class = match (d[5], d[6], d[7]) {
                        (3, 1, 1) => Class::Keyboard,
                        (3, 1, 2) => Class::Mouse,
                        (9, 0, 0..=2) => Class::Hub,
                        (8, 6, 0x50) => Class::Storage,
                        _ => Class::None,
                    };
                    if class != Class::None {
                        if out.count == INTERFACES || usize::from(d[4]) > ENDPOINTS {
                            return Err(Error::Limit);
                        }
                        let i = out.count;
                        out.count += 1;
                        out.interfaces[i].number = d[2];
                        out.interfaces[i].class = class;
                        expected = usize::from(d[4]);
                        current = Some(i);
                    }
                }
            }
            5 => {
                if n < 7 {
                    return Err(Error::Invalid);
                }
                if let Some(i) = current {
                    let interface = &mut out.interfaces[i];
                    if interface.count == ENDPOINTS || interface.count >= expected {
                        return Err(Error::Limit);
                    }
                    let address = d[2];
                    let kind = d[3] & 3;
                    let packet = u16::from_le_bytes([d[4], d[5]]);
                    if address & 0x70 != 0
                        || address & 15 == 0
                        || !matches!(kind, 2 | 3)
                        || packet == 0
                        || packet & !0x7ff != 0
                        || packet > 1024
                        || (speed == Speed::Low && (kind != 3 || packet > 8))
                        || (speed == Speed::Full && packet > 64)
                        || (speed == Speed::Full
                            && kind == 2
                            && !matches!(packet, 8 | 16 | 32 | 64))
                        || (speed == Speed::High && kind == 2 && packet != 512)
                        || (speed == Speed::Super && kind == 2 && packet != 1024)
                        || interface.endpoints[..interface.count]
                            .iter()
                            .any(|e| e.address == address)
                    {
                        return Err(Error::Invalid);
                    }
                    let e = Endpoint {
                        address,
                        kind,
                        packet,
                        interval: d[6],
                        burst: 0,
                    };
                    e.xhci_interval(speed)?;
                    interface.endpoints[interface.count] = e;
                    interface.count += 1;
                }
            }
            48 => {
                if n < 6 || speed != Speed::Super || last_type != 5 {
                    return Err(Error::Invalid);
                }
                if let Some(i) = current {
                    let interface = &mut out.interfaces[i];
                    if interface.count == 0 || d[2] > 15 {
                        return Err(Error::Invalid);
                    }
                    let e = &mut interface.endpoints[interface.count - 1];
                    // Streams and isochronous scheduling are deliberately unavailable.
                    if d[3] != 0 {
                        return Err(Error::Unsupported);
                    }
                    e.burst = d[2];
                    companions[i] |= 1 << e.dci();
                }
            }
            _ => {}
        }
        last_type = d[1];
        offset += n;
    }
    if let Some(i) = current
        && out.interfaces[i].count != expected
    {
        return Err(Error::Invalid);
    }
    if seen.count_ones() != u32::from(bytes[4]) {
        return Err(Error::Invalid);
    }
    for (index, i) in out.interfaces[..out.count].iter().enumerate() {
        let endpoints = &i.endpoints[..i.count];
        let valid = match i.class {
            Class::Storage => {
                i.count == 2
                    && endpoints.iter().all(|e| e.kind == 2)
                    && endpoints[0].input() != endpoints[1].input()
            }
            Class::Keyboard | Class::Mouse | Class::Hub => {
                i.count == 1
                    && endpoints[0].kind == 3
                    && endpoints[0].input()
                    && endpoints[0].packet
                        >= match i.class {
                            Class::Keyboard => 8,
                            Class::Mouse => 3,
                            _ => 1,
                        }
            }
            Class::None => false,
        };
        if !valid {
            return Err(Error::Unsupported);
        }
        if speed == Speed::Super
            && endpoints
                .iter()
                .any(|e| companions[index] & (1 << e.dci()) == 0)
        {
            return Err(Error::Invalid);
        }
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Hub {
    pub ports: u8,
    pub power_delay_ms: u16,
    pub think_time: u8,
}
pub fn hub(bytes: &[u8]) -> Result<Hub> {
    if bytes.len() < 9
        || bytes[1] != 0x29
        || usize::from(bytes[0]) > bytes.len()
        || bytes[0] < 9
        || bytes[2] == 0
        || bytes[2] > 8
    {
        return Err(Error::Unsupported);
    }
    let characteristics = u16::from_le_bytes([bytes[3], bytes[4]]);
    let required = 7 + 2 * ((usize::from(bytes[2]) + 1).div_ceil(8));
    if usize::from(bytes[0]) != required || bytes.len() < required {
        return Err(Error::Invalid);
    }
    Ok(Hub {
        ports: bytes[2],
        power_delay_ms: u16::from(bytes[5]) * 2,
        think_time: ((characteristics >> 5) & 3) as u8,
    })
}
pub fn route(parent: u32, depth: u8, port: u8) -> Result<u32> {
    if depth >= 5
        || !(1..=15).contains(&port)
        || parent & !0x000f_ffff != 0
        || parent >> (u32::from(depth) * 4) != 0
    {
        return Err(Error::Limit);
    }
    Ok(parent | (u32::from(port) << (u32::from(depth) * 4)))
}

pub fn cbw(tag: u32, bytes: u32, input: bool, cdb: &[u8]) -> Result<[u8; 31]> {
    if tag == 0 || cdb.is_empty() || cdb.len() > 16 || bytes as usize > TRANSFER_BYTES {
        return Err(Error::Limit);
    }
    let mut out = [0; 31];
    out[..4].copy_from_slice(&0x43425355u32.to_le_bytes());
    out[4..8].copy_from_slice(&tag.to_le_bytes());
    out[8..12].copy_from_slice(&bytes.to_le_bytes());
    out[12] = if input { 128 } else { 0 };
    out[14] = cdb.len() as u8;
    out[15..15 + cdb.len()].copy_from_slice(cdb);
    Ok(out)
}
pub fn csw(bytes: &[u8], tag: u32, expected: u32, actual: usize) -> Result<()> {
    if bytes.len() != 13
        || bytes[..4] != 0x53425355u32.to_le_bytes()
        || bytes[4..8] != tag.to_le_bytes()
    {
        return Err(Error::Transport);
    }
    let residue = u32::from_le_bytes(bytes[8..12].try_into().map_err(|_| Error::Invalid)?);
    if residue > expected || expected as usize != actual || residue != 0 || bytes[12] > 1 {
        return Err(Error::Transport);
    }
    if bytes[12] != 0 {
        return Err(Error::Command);
    }
    Ok(())
}
pub fn capacity10(bytes: &[u8]) -> Result<u64> {
    if bytes.len() != 8 || bytes[4..8] != 512u32.to_be_bytes() {
        return Err(Error::Unsupported);
    }
    let last = u32::from_be_bytes(bytes[..4].try_into().map_err(|_| Error::Invalid)?);
    if last == u32::MAX {
        return Err(Error::Unsupported);
    }
    Ok(u64::from(last) + 1)
}
pub fn block_cdb(write: bool, sector: u64, bytes: usize, capacity: u64) -> Result<[u8; 10]> {
    if bytes == 0
        || !bytes.is_multiple_of(512)
        || bytes > TRANSFER_BYTES
        || sector > u64::from(u32::MAX)
        || sector
            .checked_add((bytes / 512) as u64)
            .is_none_or(|e| e > capacity)
    {
        return Err(Error::Limit);
    }
    let mut out = [0; 10];
    out[0] = if write { 0x2a } else { 0x28 };
    out[2..6].copy_from_slice(&(sector as u32).to_be_bytes());
    out[7..9].copy_from_slice(&((bytes / 512) as u16).to_be_bytes());
    Ok(out)
}
/// This is a routing/scope marker, not an authentication or installation proof.
/// The BSP additionally binds the exact USB path and expected volume identity.
pub fn volume_marker(bytes: &[u8], id: [u8; 16], sectors: u64) -> Result<()> {
    if bytes.len() != 512
        || bytes[..16] != VOLUME_MAGIC
        || bytes[16..32] != id
        || bytes[32..40] != sectors.to_le_bytes()
        || bytes[40..].iter().any(|&n| n != 0)
        || id == [0; 16]
        || sectors < 2
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Keyboard {
    previous: [u8; 6],
    pub caps: bool,
}
impl Keyboard {
    pub const fn new() -> Self {
        Self {
            previous: [0; 6],
            caps: false,
        }
    }
    /// Returns only newly pressed physical USB usages. The caller maps positions,
    /// never text; rollover/loss clears the previous report and yields no keys.
    pub fn report(&mut self, bytes: &[u8]) -> Result<([u8; 6], u8)> {
        if bytes.len() != 8 || bytes[1] != 0 || bytes[2..].iter().any(|n| (1..=3).contains(n)) {
            self.previous = [0; 6];
            return Err(Error::Invalid);
        }
        let mut out = [0; 6];
        let mut n = 0;
        for (i, &key) in bytes[2..].iter().enumerate() {
            if key != 0 && bytes[2..2 + i].contains(&key) {
                self.previous = [0; 6];
                return Err(Error::Invalid);
            }
        }
        for (i, &key) in bytes[2..].iter().enumerate() {
            if key == 0 {
                continue;
            }
            if bytes[2..2 + i].contains(&key) {
                self.previous = [0; 6];
                return Err(Error::Invalid);
            }
            if !self.previous.contains(&key) {
                out[n] = key;
                n += 1;
                if key == 0x39 {
                    self.caps = !self.caps
                }
            }
        }
        self.previous.copy_from_slice(&bytes[2..]);
        let modifiers = u8::from(bytes[0] & 0x02 != 0)
            | (u8::from(bytes[0] & 0x20 != 0) << 1)
            | (u8::from(self.caps) << 2)
            | (u8::from(bytes[0] & 0x40 != 0) << 3)
            | (u8::from(bytes[0] & 1 != 0) << 4)
            | (u8::from(bytes[0] & 16 != 0) << 5)
            | (u8::from(bytes[0] & 4 != 0) << 6);
        Ok((out, modifiers))
    }
}
/// USB keyboard usages to the physical Linux/OGEN positions consumed by the
/// existing input method. No locale, shortcut or text policy in the driver.
pub fn physical_key(usage: u8) -> Option<u16> {
    const LETTERS: [u16; 26] = [
        30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17,
        45, 21, 44,
    ];
    match usage {
        4..=29 => Some(LETTERS[usize::from(usage - 4)]),
        30..=38 => Some(u16::from(usage - 28)),
        39 => Some(11),
        40 => Some(28),
        41 => Some(1),
        42 => Some(14),
        43 => Some(15),
        44 => Some(57),
        45 => Some(12),
        46 => Some(13),
        47 => Some(26),
        48 => Some(27),
        49 => Some(43),
        50 => Some(86),
        51 => Some(39),
        52 => Some(40),
        53 => Some(41),
        54 => Some(51),
        55 => Some(52),
        56 => Some(53),
        57 => Some(58),
        58..=67 => Some(u16::from(usage + 1)),
        68 => Some(87),
        69 => Some(88),
        73 => Some(110),
        74 => Some(102),
        75 => Some(104),
        76 => Some(111),
        77 => Some(107),
        78 => Some(109),
        79 => Some(106),
        80 => Some(105),
        81 => Some(108),
        82 => Some(103),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const STORAGE: [u8; 32] = [
        9, 2, 32, 0, 1, 1, 0, 128, 50, 9, 4, 0, 0, 2, 8, 6, 80, 0, 7, 5, 0x81, 2, 0, 2, 0, 7, 5, 2,
        2, 0, 2, 0,
    ];
    #[test]
    fn descriptors_are_bounded_and_bot_only() {
        let c = configuration(&STORAGE, Speed::High).unwrap();
        assert_eq!(c.interfaces[0].class, Class::Storage);
        let mut b = STORAGE;
        b[16] = 98;
        assert_eq!(configuration(&b, Speed::High).unwrap().count, 0);
        b = STORAGE;
        b[18] = 0;
        assert!(configuration(&b, Speed::High).is_err());
        b = STORAGE;
        b[27] = 0x81;
        assert!(configuration(&b, Speed::High).is_err());
        for n in 0..STORAGE.len() {
            assert!(configuration(&STORAGE[..n], Speed::High).is_err());
        }
    }
    #[test]
    fn intervals_routes_and_hubs() {
        let e = Endpoint {
            kind: 3,
            interval: 10,
            ..Endpoint::EMPTY
        };
        assert_eq!(e.xhci_interval(Speed::Full), Ok(6));
        assert_eq!(e.xhci_interval(Speed::High), Ok(9));
        assert_eq!(route(0, 0, 2), Ok(2));
        assert_eq!(route(2, 1, 3), Ok(0x32));
        assert!(route(2, 0, 3).is_err());
        assert!(route(0, 5, 1).is_err());
        assert_eq!(
            hub(&[9, 0x29, 7, 0, 0, 50, 0, 0, 0])
                .unwrap()
                .power_delay_ms,
            100
        );
        assert!(hub(&[9, 0x29, 255, 0, 0, 0, 0, 0, 0]).is_err());
    }
    #[test]
    fn wrappers_reject_tag_residue_phase_short_and_failed_status() {
        let cb = cbw(7, 512, true, &[0x28; 10]).unwrap();
        assert_eq!(&cb[..4], &[85, 83, 66, 67]);
        assert_eq!(cb.len(), 31);
        let mut s = [0; 13];
        s[..4].copy_from_slice(&0x53425355u32.to_le_bytes());
        s[4..8].copy_from_slice(&7u32.to_le_bytes());
        assert_eq!(csw(&s, 7, 512, 512), Ok(()));
        assert!(csw(&s, 8, 512, 512).is_err());
        assert!(csw(&s, 7, 512, 511).is_err());
        s[12] = 1;
        assert_eq!(csw(&s, 7, 512, 512), Err(Error::Command));
        s[12] = 2;
        assert!(csw(&s, 7, 512, 512).is_err());
        s[12] = 0;
        s[8] = 1;
        assert!(csw(&s, 7, 512, 512).is_err());
    }
    #[test]
    fn block_capacity_and_overflow() {
        assert_eq!(capacity10(&[0, 0, 0, 127, 0, 0, 2, 0]), Ok(128));
        assert!(capacity10(&[255, 255, 255, 255, 0, 0, 2, 0]).is_err());
        assert!(block_cdb(true, u64::MAX, 512, u64::MAX).is_err());
        assert!(block_cdb(true, 127, 1024, 128).is_err());
        assert_eq!(block_cdb(false, 1, 512, 128).unwrap()[8], 1);
    }
    #[test]
    fn volume_scope_requires_exact_identity_and_entire_sector() {
        let mut b = [0; 512];
        b[..16].copy_from_slice(&VOLUME_MAGIC);
        b[16..32].copy_from_slice(&[1; 16]);
        b[32..40].copy_from_slice(&128u64.to_le_bytes());
        assert_eq!(volume_marker(&b, [1; 16], 128), Ok(()));
        assert!(volume_marker(&b, [2; 16], 128).is_err());
        b[511] = 1;
        assert!(volume_marker(&b, [1; 16], 128).is_err());
    }
    #[test]
    fn keyboard_edges_rollover_and_locale_independent_positions() {
        let mut k = Keyboard::new();
        let b = [2, 0, 4, 5, 0, 0, 0, 0];
        assert_eq!(k.report(&b), Ok(([4, 5, 0, 0, 0, 0], 1)));
        assert_eq!(k.report(&b), Ok(([0; 6], 1)));
        assert!(k.report(&[0, 0, 1, 1, 1, 1, 1, 1]).is_err());
        assert_eq!(physical_key(4), Some(30));
        assert_eq!(physical_key(82), Some(103));
        assert_eq!(physical_key(255), None);
    }
    #[test]
    fn all_truncated_and_mutated_descriptors_stay_bounded() {
        for i in 0..STORAGE.len() {
            for value in [0, 1, 2, 3, 7, 31, 63, 127, 255] {
                let mut b = STORAGE;
                b[i] = value;
                let _ = configuration(&b, Speed::High);
            }
        }
        let mut b = STORAGE;
        b[4] = 2;
        assert!(configuration(&b, Speed::High).is_err());
        assert!(configuration(&STORAGE, Speed::Super).is_err());
        assert!(hub(&[11, 0x29, 8, 0, 0, 0, 0, 0, 0]).is_err());
        assert!(hub(&[11, 0x29, 8, 0, 0, 0, 0, 0, 0, 0, 0]).is_ok());
        let mut k = Keyboard::new();
        assert!(k.report(&[0, 0, 57, 57, 0, 0, 0, 0]).is_err());
        assert!(!k.caps);
    }
}
