//! Closed static ELF64 capsule. The legacy application image contract is not
//! widened. Dynamic loaders, writable code and unbounded TLS are rejected.
use crate::{Error, IMAGE_BYTES};
pub const BASE: u64 = 0x6000_0000;
pub const STACK: u64 = 0x63fc_0000;
// The private heap must not alias identity-mapped GOP/PCI BARs below4GiB.
// All backing remains BSP-owned RAM; this is a separate user virtual window.
pub const PRIVATE: u64 = 0x20_0000_0000;
pub const MODEL: u64 = 0x10_0000_0000;
pub const MODEL_WINDOW_BYTES: u64 =
    crate::MODEL_BYTES.div_ceil(1024 * 1024 * 1024) * 1024 * 1024 * 1024;
pub const VIRTUAL_WINDOWS: [(u64, u64); 4] = [
    (BASE, IMAGE_BYTES),
    (STACK - 4096, crate::STACK_BYTES + 8192),
    (PRIVATE, crate::PRIVATE_BYTES),
    (MODEL, MODEL_WINDOW_BYTES),
];
const _: () = {
    assert!(PRIVATE.is_multiple_of(1024 * 1024 * 1024));
    assert!(MODEL.is_multiple_of(1024 * 1024 * 1024));
    assert!(PRIVATE + crate::PRIVATE_BYTES < 1u64 << 47);
    assert!(MODEL + MODEL_WINDOW_BYTES < 1u64 << 47);
};
/// Fail closed for every identity mapping which could alias an EL0 window.
/// This covers variable GOP/PCI extents and guards, not a QEMU-only BAR value.
pub fn overlaps_virtual(start: u64, bytes: u64) -> bool {
    let Some(end) = start.checked_add(bytes) else {
        return true;
    };
    bytes == 0
        || VIRTUAL_WINDOWS
            .iter()
            .any(|&(other, size)| start < other + size && other < end)
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Segment {
    pub offset: u64,
    pub address: u64,
    pub file_bytes: u64,
    pub memory_bytes: u64,
    pub flags: u8,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Image {
    pub entry: u64,
    pub segments: [Segment; 16],
    pub count: usize,
    pub phdr: u64,
    pub phnum: u16,
    pub end: u64,
}
fn word(bytes: &[u8], at: usize, count: usize) -> Result<u64, Error> {
    let data = bytes
        .get(at..at.checked_add(count).ok_or(Error::Invalid)?)
        .ok_or(Error::Invalid)?;
    Ok(data
        .iter()
        .enumerate()
        .fold(0, |value, (i, byte)| value | u64::from(*byte) << (8 * i)))
}
impl Image {
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() as u64 > IMAGE_BYTES
            || bytes.get(..7) != Some(b"\x7fELF\x02\x01\x01")
            || word(bytes, 16, 2)? != 2
            || word(bytes, 18, 2)? != 62
            || word(bytes, 20, 4)? != 1
            || word(bytes, 52, 2)? != 64
            || word(bytes, 54, 2)? != 56
        {
            return Err(Error::Invalid);
        }
        let at = usize::try_from(word(bytes, 32, 8)?).map_err(|_| Error::Invalid)?;
        let count = word(bytes, 56, 2)? as usize;
        if count == 0
            || count > 16
            || at
                .checked_add(count * 56)
                .is_none_or(|end| end > bytes.len())
        {
            return Err(Error::Limit);
        }
        let mut image = Self {
            entry: word(bytes, 24, 8)?,
            segments: [Segment::default(); 16],
            count: 0,
            phdr: 0,
            phnum: count as u16,
            end: BASE,
        };
        for n in 0..count {
            let p = at + n * 56;
            let kind = word(bytes, p, 4)?;
            if kind == 2 || kind == 3 || (kind == 0x6474e551 && word(bytes, p + 4, 4)? & 1 != 0) {
                return Err(Error::Unsupported);
            }
            if kind == 7 && word(bytes, p + 40, 8)? > 65536 {
                return Err(Error::Limit);
            }
            if kind != 1 {
                continue;
            }
            let s = Segment {
                flags: u8::try_from(word(bytes, p + 4, 4)?).map_err(|_| Error::Invalid)?,
                offset: word(bytes, p + 8, 8)?,
                address: word(bytes, p + 16, 8)?,
                file_bytes: word(bytes, p + 32, 8)?,
                memory_bytes: word(bytes, p + 40, 8)?,
            };
            let end = s
                .address
                .checked_add(s.memory_bytes)
                .ok_or(Error::Invalid)?;
            if !matches!(s.flags, 4..=6)
                || s.address != word(bytes, p + 24, 8)?
                || s.address < BASE
                || end > BASE + IMAGE_BYTES
                || s.memory_bytes == 0
                || s.file_bytes > s.memory_bytes
                || s.offset
                    .checked_add(s.file_bytes)
                    .is_none_or(|end| end > bytes.len() as u64)
                || s.address % 4096 != s.offset % 4096
                || word(bytes, p + 48, 8)? != 4096
            {
                return Err(Error::Invalid);
            }
            for old in &image.segments[..image.count] {
                let a = old.address & !4095;
                let b = (old.address + old.memory_bytes + 4095) & !4095;
                if (s.address & !4095) < b && a < ((end + 4095) & !4095) {
                    return Err(Error::Conflict);
                }
            }
            if s.offset <= at as u64 && s.offset + s.file_bytes >= (at + count * 56) as u64 {
                image.phdr = s.address + (at as u64 - s.offset);
            }
            image.end = image.end.max(end);
            image.segments[image.count] = s;
            image.count += 1;
        }
        if image.phdr == 0
            || !image.segments[..image.count].iter().any(|s| {
                s.flags == 5 && image.entry >= s.address && image.entry < s.address + s.file_bytes
            })
        {
            return Err(Error::Invalid);
        }
        Ok(image)
    }
    pub fn writable(&self, address: u64, bytes: u64) -> bool {
        self.segments[..self.count].iter().any(|s| {
            s.flags == 6
                && bytes != 0
                && address >= s.address
                && address
                    .checked_add(bytes)
                    .is_some_and(|end| end <= s.address + s.memory_bytes)
        })
    }
    pub fn readable(&self, address: u64, bytes: u64) -> bool {
        self.segments[..self.count].iter().any(|s| {
            bytes != 0
                && address >= s.address
                && address
                    .checked_add(bytes)
                    .is_some_and(|end| end <= s.address + s.memory_bytes)
        })
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec;
    fn put(bytes: &mut [u8], at: usize, n: usize, value: u64) {
        bytes[at..at + n].copy_from_slice(&value.to_le_bytes()[..n]);
    }
    fn fixture() -> std::vec::Vec<u8> {
        let mut v = vec![0; 4097];
        v[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        for (at, n, x) in [
            (16, 2, 2),
            (18, 2, 62),
            (20, 4, 1),
            (24, 8, BASE + 4096),
            (32, 8, 64),
            (52, 2, 64),
            (54, 2, 56),
            (56, 2, 2),
        ] {
            put(&mut v, at, n, x);
        }
        for (i, offset, address, flags, file) in
            [(0, 0, BASE, 4, 512), (1, 4096, BASE + 4096, 5, 1)]
        {
            let p = 64 + i * 56;
            for (at, n, x) in [
                (p, 4, 1),
                (p + 4, 4, flags),
                (p + 8, 8, offset),
                (p + 16, 8, address),
                (p + 24, 8, address),
                (p + 32, 8, file),
                (p + 40, 8, 4096),
                (p + 48, 8, 4096),
            ] {
                put(&mut v, at, n, x);
            }
        }
        v
    }
    #[test]
    fn static_capsule_never_widens_legacy_or_accepts_writable_code() {
        let v = fixture();
        let image = Image::parse(&v).unwrap();
        assert_eq!(image.entry, BASE + 4096);
        assert_eq!(image.count, 2);
        assert!(!image.writable(image.entry, 1));
        assert!(image.readable(image.entry, 1));
        for cut in 0..v.len() {
            assert!(Image::parse(&v[..cut]).is_err());
        }
        for (at, n, x) in [
            (18, 2, 183),
            (20, 4, 2),
            (52, 2, 32),
            (32, 8, u64::MAX),
            (56, 2, 17),
            (24, 8, BASE),
            (120 + 4, 4, 7),
            (120 + 48, 8, 2048),
            (120, 4, 3),
            (120, 4, 2),
        ] {
            let mut bad = v.clone();
            put(&mut bad, at, n, x);
            assert!(Image::parse(&bad).is_err(), "field {at}");
        }
    }
    #[test]
    fn page_aliases_and_extent_overflow_are_rejected() {
        let mut bad = fixture();
        for (at, x) in [
            (120 + 8, 2048),
            (120 + 16, BASE + 2048),
            (120 + 24, BASE + 2048),
        ] {
            put(&mut bad, at, 8, x);
        }
        assert_eq!(Image::parse(&bad), Err(Error::Conflict));
        let mut bad = fixture();
        put(&mut bad, 120 + 40, 8, u64::MAX);
        assert_eq!(Image::parse(&bad), Err(Error::Invalid));
    }
    #[test]
    fn variable_hardware_extents_must_not_alias_owned_virtual_windows() {
        for (start, bytes) in VIRTUAL_WINDOWS {
            assert!(overlaps_virtual(start, 1));
            assert!(overlaps_virtual(start - 4096, 4097));
            assert!(overlaps_virtual(start + bytes - 1, 4096));
            assert!(!overlaps_virtual(start - 4096, 4096));
            assert!(!overlaps_virtual(start + bytes, 4096));
        }
        assert!(!overlaps_virtual(0x8000_0000, 64 * 1024 * 1024));
        assert!(overlaps_virtual(u64::MAX - 4095, 8192));
        assert!(overlaps_virtual(0, 0));
    }
}
