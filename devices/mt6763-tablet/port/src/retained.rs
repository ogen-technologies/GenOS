//! Board-owned retained SRAM diagnostic ABI, independently implemented in Rust.
//! Only the existing kernel progress word may be changed. Never initialize or
//! replace firmware headers, PL/LK records, exception type or reset controls.
//! Layout is cross-checked against this tablet's LK and the published ABI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Bounds,
    Unsupported,
}

pub const ADDRESS: usize = 0x0011_d000;
pub const CAPACITY: u32 = 0x800;
pub const SIGNATURE: u32 = 0x4347_4244;
pub const TAG: u32 = 0x4f47_0000;
pub const HEADER_WORDS: usize = 16;
/// Host metadata mirrors this board-only delay; checked by the port workflow.
pub const TRACE_RESET_SECONDS: u64 = 12;

/// Return one validated word index in the existing kernel diagnostic area.
/// LK reserves PL/current+previous, then LK/current+previous; the Linux/OS
/// section starts afterwards. Offsets are checked before any target write.
pub fn progress_word(header: &[u32; HEADER_WORDS]) -> Result<usize, Error> {
    let [
        signature,
        pl,
        previous_pl,
        pl_size,
        lk,
        previous_lk,
        lk_size,
        _,
        _,
        _,
        size,
        kernel,
        console,
        ..,
    ] = *header;
    if signature != SIGNATURE || size != CAPACITY || pl != 64 || lk_size != 64 {
        return Err(Error::Invalid);
    }
    if pl_size == 0 || pl_size > 256 {
        return Err(Error::Bounds);
    }
    let pl_span = (pl_size + 63) & !63;
    if previous_pl != pl + pl_span
        || lk != previous_pl + pl_span
        || previous_lk != lk + 64
        || kernel != previous_lk + 64
        || kernel > CAPACITY - 64
        || console < kernel + 64
        || console > CAPACITY
        || !console.is_multiple_of(64)
    {
        return Err(Error::Bounds);
    }
    Ok((kernel / 4) as usize)
}

pub fn progress(stage: u8, exception_level: u8) -> Result<u32, Error> {
    if !matches!(exception_level, 1 | 2) {
        return Err(Error::Unsupported);
    }
    Ok(TAG | (u32::from(stage) << 4) | u32::from(exception_level))
}
