//! Small diagnostic record compatible with a reserved, non-ECC RAM console.
//! This describes bytes only; the BSP owns the reservation and volatile commit.
pub const SIGNATURE: u32 = 0x4347_4244;
const HEADER_BYTES: usize = 12;
const BODY: &[u8] =
    b"OGEN_BOOT_V1 id=00050001 stage=00000000 a=0000000000000000 b=0000000000000000\n";
pub const RECORD_BYTES: usize = HEADER_BYTES + BODY.len();

fn field(bytes: &mut [u8], key: &[u8], digits: usize, mut value: u64) {
    let start = bytes
        .windows(key.len())
        .position(|part| part == key)
        .unwrap()
        + key.len();
    for index in (start..start + digits).rev() {
        bytes[index] = b"0123456789abcdef"[(value & 15) as usize];
        value >>= 4;
    }
}

pub fn record(stage: u32, a: u64, b: u64) -> [u8; RECORD_BYTES] {
    let mut bytes = [0; RECORD_BYTES];
    bytes[..4].copy_from_slice(&SIGNATURE.to_le_bytes());
    // A linear, non-wrapped record: the next write index equals its length.
    bytes[4..8].copy_from_slice(&(BODY.len() as u32).to_le_bytes());
    bytes[8..12].copy_from_slice(&(BODY.len() as u32).to_le_bytes());
    bytes[HEADER_BYTES..].copy_from_slice(BODY);
    field(&mut bytes[HEADER_BYTES..], b"stage=", 8, stage.into());
    field(&mut bytes[HEADER_BYTES..], b" a=", 16, a);
    field(&mut bytes[HEADER_BYTES..], b" b=", 16, b);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_record_has_a_consistent_console_header_and_exact_fields() {
        let bytes = record(0xe1, 0x9600_0040, 0x4008_1234);
        assert_eq!(
            u32::from_le_bytes(bytes[..4].try_into().unwrap()),
            SIGNATURE
        );
        assert_eq!(
            u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize,
            bytes.len() - 12
        );
        assert_eq!(bytes[4..8], bytes[8..12]);
        assert_eq!(
            &bytes[12..],
            b"OGEN_BOOT_V1 id=00050001 stage=000000e1 a=0000000096000040 b=0000000040081234\n"
        );
        assert!(bytes.len() < 128);
    }
}
