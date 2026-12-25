//! Immutable launch policy for a supervised release, never a firmware permit.
//! The modes share executable bytes. Only this read-only record changes.
use crate::Error;

pub const BYTES: usize = 64;
pub const MAGIC: [u8; 16] = *b"OGENSUPERVISE01\0";
pub const EPISODE_SECONDS: u32 = 600;
pub const BOOT_LIMIT_SECONDS: u32 = 660;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Permanent,
    Qualification,
    BootFault,
    Closure,
}

pub const fn encode(mode: Mode) -> [u8; BYTES] {
    let mut bytes = [0; BYTES];
    let mut index = 0;
    while index < MAGIC.len() {
        bytes[index] = MAGIC[index];
        index += 1;
    }
    bytes[16] = 1;
    bytes[18] = match mode {
        Mode::Permanent => 0,
        Mode::Qualification => 1,
        Mode::BootFault => 2,
        Mode::Closure => 3,
    };
    bytes[19] = !bytes[18];
    let episode = EPISODE_SECONDS.to_le_bytes();
    let limit = BOOT_LIMIT_SECONDS.to_le_bytes();
    index = 0;
    while index < 4 {
        bytes[20 + index] = episode[index];
        bytes[24 + index] = limit[index];
        index += 1;
    }
    bytes
}

pub fn decode(bytes: &[u8]) -> Result<Mode, Error> {
    if bytes.len() != BYTES {
        return Err(Error::Truncated);
    }
    let mode = match bytes[18] {
        0 => Mode::Permanent,
        1 => Mode::Qualification,
        2 => Mode::BootFault,
        3 => Mode::Closure,
        _ => return Err(Error::Invalid),
    };
    if bytes[..16] != MAGIC
        || bytes[16..18] != [1, 0]
        || bytes[19] != !bytes[18]
        || bytes[20..24] != EPISODE_SECONDS.to_le_bytes()
        || bytes[24..28] != BOOT_LIMIT_SECONDS.to_le_bytes()
        || bytes[28..].iter().any(|&byte| byte != 0)
    {
        return Err(Error::Invalid);
    }
    Ok(mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_reviewed_modes_are_accepted() {
        for mode in [
            Mode::Permanent,
            Mode::Qualification,
            Mode::BootFault,
            Mode::Closure,
        ] {
            assert_eq!(decode(&encode(mode)), Ok(mode));
            for at in 0..BYTES {
                let mut corrupt = encode(mode);
                corrupt[at] ^= 0x80;
                assert!(decode(&corrupt).is_err(), "byte {at}");
            }
        }
        assert!(decode(&[0; BYTES]).is_err());
        assert!(decode(&encode(Mode::Permanent)[..BYTES - 1]).is_err());
        assert!(decode(&[0; BYTES + 1]).is_err());
    }

    #[test]
    fn qualification_cannot_change_duration_reserved_fields_or_normal_execution() {
        let a = encode(Mode::Permanent);
        let b = encode(Mode::Qualification);
        let differences: [usize; 2] = [18, 19];
        for at in 0..BYTES {
            assert_eq!(a[at] != b[at], differences.contains(&at));
        }
        assert_eq!(u32::from_le_bytes(b[20..24].try_into().unwrap()), 600);
        assert_eq!(u32::from_le_bytes(b[24..28].try_into().unwrap()), 660);
    }
}
