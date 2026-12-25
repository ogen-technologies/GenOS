//! Explicit energy policy; independent of accessibility, crypto and board DVFS.
use crate::graphics::Mode;

pub const PERIOD_US: u64 = 100_000;
pub const CPU_BUDGET_US: u64 = 30_000;
/// CPU0 v1 capacity. This is executed OS time, never a clock-frequency request.
pub const CPU_CAPACITY_PPM: u32 = (CPU_BUDGET_US * 1_000_000 / PERIOD_US) as u32;
pub const PRESENTATION_HZ: u32 = 30;
pub const PRESENTATION_INTERVAL_US: u64 = 1_000_000u64.div_ceil(PRESENTATION_HZ as u64);

pub const fn graphics(enabled: bool, preferred: Mode) -> Mode {
    if enabled && matches!(preferred, Mode::Maximum) {
        Mode::Balanced
    } else {
        preferred
    }
}
pub fn encode_record(enabled: bool) -> [u8; 16] {
    let mut out = [0; 16];
    out[..5].copy_from_slice(b"OGEN\x01");
    out[5] = u8::from(enabled);
    out
}
pub fn decode_record(bytes: &[u8]) -> Option<bool> {
    if bytes.len() != 16
        || &bytes[..5] != b"OGEN\x01"
        || bytes[5] > 1
        || bytes[6..].iter().any(|b| *b != 0)
    {
        return None;
    }
    Some(bytes[5] == 1)
}
