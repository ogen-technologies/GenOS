//! Immutable IANA timezone data; lookup does not allocate or consult a network.
mod version {
    include!("timezone_version.rs");
}
pub use version::VERSION;
const DATA: &[u8] = include_bytes!("timezones.bin");
fn word(at: usize) -> u32 {
    u32::from_le_bytes(DATA[at..at + 4].try_into().expect("embedded tzdata"))
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TimeZone(u16);
impl TimeZone {
    pub const PARIS: Self = Self(version::PARIS_INDEX);
    pub const UTC: Self = Self(version::UTC_INDEX);
    pub fn count() -> usize {
        word(8) as usize
    }
    pub fn at(index: usize) -> Option<Self> {
        (index < Self::count()).then_some(Self(index as u16))
    }
    pub fn index(self) -> usize {
        usize::from(self.0)
    }
    pub fn name(self) -> &'static str {
        let at = 12 + self.index() * 56;
        let bytes = &DATA[at..at + 48];
        core::str::from_utf8(&bytes[..bytes.iter().position(|b| *b == 0).unwrap_or(48)])
            .expect("IANA name")
    }
    pub fn find(name: &str) -> Option<Self> {
        let (mut lo, mut hi) = (0, Self::count());
        while lo < hi {
            let mid = (lo + hi) / 2;
            let zone = Self(mid as u16);
            match zone.name().cmp(name) {
                core::cmp::Ordering::Less => lo = mid + 1,
                core::cmp::Ordering::Greater => hi = mid,
                core::cmp::Ordering::Equal => return Some(zone),
            }
        }
        None
    }
    pub fn offset(self, utc: u64) -> Option<i32> {
        let utc = u32::try_from(utc).ok()?;
        let entry = 12 + self.index() * 56;
        let start = 12 + Self::count() * 56 + word(entry + 48) as usize * 8;
        let (mut lo, mut hi) = (0, word(entry + 52) as usize);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if word(start + mid * 8) <= utc {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        (lo > 0).then(|| word(start + (lo - 1) * 8 + 4) as i32)
    }
    pub fn local_seconds(self, utc: u64) -> Option<u64> {
        utc.checked_add_signed(i64::from(self.offset(utc)?))
    }
}
