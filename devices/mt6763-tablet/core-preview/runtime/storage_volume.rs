//! One factory boot over a newly allocated immutable file extent. The normal
//! BSP still exposes no system disk; no user partition is formatted here.
use super::storage_survey::Registers;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use gen_hal::services::BlockDevice;
use ogen_device_lab_agent::{
    storage::Header,
    storage_volume::{FILE_BYTES, GUARD_SECTORS, VOLUME_SECTORS, VolumePlan, WRITE_LIMIT},
};
use ogen_t40_port::msdc::pio;
#[used]
static DATA: &[u8] = include_bytes!(env!("GEN_OS_STORAGE_VOLUME"));
#[used]
static MODE: &[u8] = if match option_env!("OGEN_T40_STORAGE_VOLUME") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
} {
    b"OGEN_NATIVE_VOLUME_ENABLED_V1"
} else {
    b"OGEN_NATIVE_VOLUME_DISABLED_V1"
};
static WATCHDOG_UNTIL: AtomicU64 = AtomicU64::new(0);
/// The unchanged Argon2id KDF can run across several timer ticks. Watchdog
/// service is allowed for at most 12 seconds, only during this factory task.
/// A stuck task cannot keep the device alive indefinitely.
pub(super) fn timer_progress() {
    let until = WATCHDOG_UNTIL.load(Ordering::Relaxed);
    if until != 0 && super::super::ticks() < until {
        super::feed();
    }
}
struct Counter;
impl pio::Counter for Counter {
    fn now(&mut self) -> u64 {
        super::super::ticks()
    }
}
struct Window;
impl Drop for Window {
    fn drop(&mut self) {
        WATCHDOG_UNTIL.store(0, Ordering::Relaxed);
    }
}
fn read(
    reader: &mut pio::Reader,
    r: &mut Registers,
    lba: u64,
    out: &mut [u8; 512],
) -> Result<(), u64> {
    super::feed();
    reader
        .read_sector(r, &mut Counter, super::super::HZ, lba, out)
        .map_err(|e| e as u64)
}
fn qualify(
    mut reader: pio::Reader,
    mut registers: Registers,
    header: Header,
    p: &VolumePlan,
    phase: &mut u64,
) -> Result<(), u64> {
    *phase = 1;
    let mut sector = [0; 512];
    read(
        &mut reader,
        &mut registers,
        p.entry_sector(header).map_err(|_| 0x301u64)?,
        &mut sector,
    )?;
    p.check_entry(header, &sector).map_err(|_| 0x302u64)?;
    let at = ((p.entry_index() - 1) % 4) as usize * 128;
    if &sector[at + 56..at + 66] != b"c\0a\0c\0h\0e\0"
        || sector[at + 66..at + 128].iter().any(|b| *b != 0)
    {
        return Err(0x303);
    }
    // Verify every byte of both guards and the initial store before granting
    // the MMIO write window. No probabilistic CRC is used for the volume data.
    for index in 0..u64::from(GUARD_SECTORS) * 2 {
        let offset = if index < u64::from(GUARD_SECTORS) {
            index
        } else {
            index + u64::from(VOLUME_SECTORS)
        };
        read(
            &mut reader,
            &mut registers,
            p.file_lba() + offset,
            &mut sector,
        )?;
        if sector
            .iter()
            .enumerate()
            .any(|(i, b)| *b != p.guard_byte(offset as usize * 512 + i))
        {
            return Err(0x304);
        }
    }
    let mut initial = Vec::new();
    initial
        .try_reserve_exact(VOLUME_SECTORS as usize * 512)
        .map_err(|_| 0x305u64)?;
    initial.resize(VOLUME_SECTORS as usize * 512, 0);
    for (index, chunk) in initial.chunks_exact_mut(512).enumerate() {
        read(
            &mut reader,
            &mut registers,
            p.first_lba() + index as u64,
            chunk.try_into().unwrap(),
        )?;
    }
    if gen_crypto::digest(&initial) != *p.preimage() {
        return Err(0x306);
    }
    drop(initial);
    // Check the board's 48 MiB heap can admit the unchanged 32 MiB KDF plus
    // store scratch. The normal UI buffers are static, not cloned on this heap.
    let mut memory = Vec::<u8>::new();
    memory
        .try_reserve_exact(34 * 1024 * 1024)
        .map_err(|_| 0x307u64)?;
    drop(memory);
    *phase = 2;
    super::trace::record(0x180, *phase, 0);
    let lease = pio::VolumeLease::new(
        p.first_lba(),
        u64::from(VOLUME_SECTORS),
        p.capacity(),
        p.rca(),
        WRITE_LIMIT,
    )
    .map_err(|e| e as u64)?;
    registers.allow_volume(p).map_err(|e| e as u64)?;
    let block = pio::Block::new(reader, registers, Counter, super::super::HZ, lease)
        .map_err(|e| e as u64)?;
    super::feed();
    WATCHDOG_UNTIL.store(
        super::super::ticks() + 12 * super::super::HZ,
        Ordering::Relaxed,
    );
    let _window = Window;
    *phase = 3;
    super::trace::record(0x180, *phase, 0);
    let start = super::super::ticks();
    let mut block = ogen_lab_volume::exercise(block, p.nonce()).map_err(|e| 0x400 + e as u64)?;
    block.flush().map_err(|e| 0x500 + e as u64)?;
    let stats = block.statistics();
    super::trace::record(0x182, stats.reads, stats.writes);
    super::trace::record(
        0x183,
        stats.flushes,
        super::super::ticks().wrapping_sub(start),
    );
    super::trace::record(
        0x184,
        u64::from(gen_crypto::CRYPTO_SUITE),
        FILE_BYTES as u64,
    );
    *phase = 4;
    Ok(())
}
pub(super) fn run(reader: pio::Reader, registers: Registers, header: Header, sectors: u32) {
    core::hint::black_box(MODE);
    let p = match VolumePlan::parse(DATA) {
        Ok(p) if p.capacity() == sectors => p,
        _ => {
            super::trace::record(0x180, 0, 0x300);
            return;
        }
    };
    super::trace::record(0x181, p.first_lba(), u64::from(VOLUME_SECTORS));
    let mut phase = 0;
    let result = qualify(reader, registers, header, &p, &mut phase);
    super::trace::record(0x180, phase, result.err().unwrap_or(0));
    super::feed();
}
