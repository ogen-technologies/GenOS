//! Bounded interpretation of the retained kernel's own charger dump.
//! No register I/O; cached log values are not authenticated sensor readings.

pub const CAPACITY: usize = 65_536;
pub const MAX_AGE_US: u64 = 30_000_000;
const MARKER: &[u8] = b"[eta696x] ";

#[derive(Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub registers: [u8; 12],
    pub age_ms: u64,
}

fn find(bytes: &[u8], token: &[u8]) -> Option<usize> {
    bytes.windows(token.len()).position(|v| v == token)
}

fn decimal(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || bytes.len() > 10 {
        return None;
    }
    bytes.iter().try_fold(0u64, |value, &b| {
        if !b.is_ascii_digit() {
            return None;
        }
        value.checked_mul(10)?.checked_add(u64::from(b - b'0'))
    })
}

fn timestamp(bytes: &[u8]) -> Option<u64> {
    bytes
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, b)| **b == b'[')
        .find_map(|(start, _)| timestamp_field(&bytes[start + 1..]))
}

fn timestamp_field(tail: &[u8]) -> Option<u64> {
    let end = tail.iter().position(|&b| b == b']')?;
    let text = tail[..end].trim_ascii();
    let dot = text.iter().position(|&b| b == b'.')?;
    if text.len() - dot - 1 != 6 {
        return None;
    }
    decimal(&text[..dot])?
        .checked_mul(1_000_000)?
        .checked_add(decimal(&text[dot + 1..])?)
}

fn hexadecimal(bytes: &[u8], at: &mut usize) -> Option<u8> {
    let start = *at;
    let mut value = 0u8;
    while let Some(&b) = bytes.get(*at) {
        let digit = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            _ => break,
        };
        if *at - start == 2 {
            return None;
        }
        value = value.checked_mul(16)?.checked_add(digit)?;
        *at += 1;
    }
    (*at > start).then_some(value)
}

/// The latest dump wins even when truncated/invalid. Never substitute an older
/// favorable dump. Errors: no dump=-61, malformed=-74, time/stale=-116.
pub fn latest(bytes: &[u8], now_us: u64) -> Result<Snapshot, i64> {
    if bytes.len() > CAPACITY {
        return Err(-74);
    }
    let start = bytes
        .windows(MARKER.len())
        .rposition(|v| v == MARKER)
        .ok_or(-61)?;
    let stamp = timestamp(&bytes[start.saturating_sub(256)..start]).ok_or(-74)?;
    let age = now_us
        .checked_sub(stamp)
        .filter(|age| *age <= MAX_AGE_US)
        .ok_or(-116)?;
    let end = bytes.len().min(start + 2048);
    let body = &bytes[start + MARKER.len()..end];
    if find(body, b"skipping non-existent adapter").is_some() {
        return Err(-74);
    }
    let mut registers = [0u8; 12];
    let mut pos = 0;
    for (index, value) in registers.iter_mut().enumerate() {
        let gap = find(&body[pos..], b"[0x")
            .filter(|n| *n <= 128)
            .ok_or(-74)?;
        pos += gap + 3;
        if hexadecimal(body, &mut pos) != Some(index as u8)
            || body.get(pos..pos + 4) != Some(b"]=0x")
        {
            return Err(-74);
        }
        pos += 4;
        *value = hexadecimal(body, &mut pos).ok_or(-74)?;
        if !body.get(pos).is_some_and(u8::is_ascii_whitespace) {
            return Err(-74);
        }
    }
    Ok(Snapshot {
        registers,
        age_ms: age / 1000,
    })
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::{format, string::String};

    fn dump() -> String {
        let mut text = String::from("<6>[ 123.123456] [eta696x] ");
        for i in 0..12 {
            text += &format!("<6>[ 123.123457] [0x{i:x}]=0x{:x} ", i * 17);
        }
        text
    }
    #[test]
    fn complete_register_order_and_age() {
        let result = latest(dump().as_bytes(), 124_123_456).unwrap();
        assert_eq!(result.age_ms, 1000);
        assert_eq!(
            result.registers,
            [0, 17, 34, 51, 68, 85, 102, 119, 136, 153, 170, 187]
        );
        let with_thread = dump().replace(
            "[ 123.123456] [eta696x]",
            "[ 123.123456] [kworker:42] [eta696x]",
        );
        assert_eq!(
            latest(with_thread.as_bytes(), 124_123_456).unwrap().age_ms,
            1000
        );
    }
    #[test]
    fn missing_corrupt_partial_or_stale_logs_are_not_evidence() {
        assert_eq!(latest(b"unrelated private text", 124_123_456), Err(-61));
        let valid = dump();
        for invalid in [
            valid.replace("[0x5]", "[0x6]"),
            valid.replace("0xbb ", "0x1bb "),
            valid.replace("123.123456", "123.12345"),
            format!("{valid}\n[ 124.123456] [eta696x] "),
            format!("{valid}skipping non-existent adapter"),
        ] {
            assert_eq!(latest(invalid.as_bytes(), 124_123_456), Err(-74));
        }
        assert_eq!(latest(valid.as_bytes(), 123_123_455), Err(-116));
        assert_eq!(latest(valid.as_bytes(), 153_123_457), Err(-116));
        assert!(latest(valid.as_bytes(), 153_123_456).is_ok());
        for cut in 0..valid.len() {
            assert!(latest(&valid.as_bytes()[..cut], 124_123_456).is_err());
        }
    }
}
