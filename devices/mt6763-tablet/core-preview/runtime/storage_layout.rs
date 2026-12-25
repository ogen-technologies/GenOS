//! T40 read capability, deadline and telemetry for the portable GPT verifier.
use ogen_device_lab_agent::storage::{self, DiskIdentity, Event, LayoutError};
use ogen_t40_port::msdc::pio;

pub fn run(
    reader: &mut pio::Reader,
    registers: &mut impl pio::Registers,
    counter: &mut impl pio::Counter,
    sectors: u32,
) -> Option<storage::Header> {
    super::trace::record(0x140, 0, 255);
    let start = counter.now();
    let (mut reads, mut restored, mut last_lba, mut phase) = (0u64, 0u64, 0u64, 0u64);
    let (mut counts, mut primary_crc, mut backup_crc, mut used, mut blocks) =
        (0u64, 0u32, 0u32, 0u64, 0u64);
    let mut verified_header = None;
    // Exact saved T40 headers have a null disk GUID. Accept it for diagnostics
    // only; partition GUID uniqueness, ranges and both CRCs are still required.
    let result = storage::verify_layout_with_identity(
        u64::from(sectors),
        DiskIdentity::ObserveMissingGuid,
        |lba, bytes| {
            if counter.now().wrapping_sub(start) > super::super::HZ * 4 {
                return Err(0x200u64);
            }
            super::feed();
            last_lba = lba;
            reader
                .read_sector(registers, counter, super::super::HZ, lba, bytes)
                .map_err(|e| e as u64)?;
            reads += 1;
            if reader.progress().configuration_restored {
                restored += 1;
            }
            Ok(())
        },
        |event| match event {
            Event::Stage(value) => phase = u64::from(value),
            Event::Mbr { crc, valid } => {
                super::trace::record(0x141, 0, u64::from(crc) | (u64::from(valid) << 32))
            }
            Event::Header {
                backup,
                lba,
                crc,
                valid,
            } => super::trace::record(
                if backup { 0x143 } else { 0x142 },
                lba,
                u64::from(crc) | (u64::from(valid) << 32),
            ),
            Event::Headers { primary, backup } => {
                verified_header = Some(primary);
                super::trace::record(
                    0x144,
                    u64::from(primary.entry_crc()) | (u64::from(backup.entry_crc()) << 32),
                    u64::from(primary.guid_crc()) | (u64::from(primary.disk_guid_present()) << 32),
                );
                let (first, last) = primary.usable();
                super::trace::record(0x145, first, last);
                super::trace::record(0x146, primary.entry_lba(), backup.entry_lba());
                counts = u64::from(primary.entry_count()) | (u64::from(primary.entry_size()) << 32);
                super::trace::record(0x147, counts, 0);
            }
            Event::Table {
                backup,
                summary,
                blocks: value,
            } => {
                if backup {
                    backup_crc = summary.crc32;
                    used |= u64::from(summary.used) << 32;
                    blocks |= value << 32;
                } else {
                    primary_crc = summary.crc32;
                    used = u64::from(summary.used);
                    blocks = value;
                }
                super::trace::record(
                    0x147,
                    counts,
                    u64::from(primary_crc) | (u64::from(backup_crc) << 32),
                );
                super::trace::record(0x148, used, blocks);
            }
        },
    );
    let error = match result {
        Ok(()) => 0,
        Err(LayoutError::Read(code)) => code,
        Err(LayoutError::Format(e)) => 0x100 + e as u64,
    };
    super::trace::record(0x140, phase, error);
    super::trace::record(0x149, reads, restored);
    let p = reader.progress();
    super::trace::record(
        0x14a,
        u64::from(p.phase)
            | (u64::from(p.transferred) << 16)
            | (u64::from(p.configuration_restored) << 32),
        u64::from(p.response) | (u64::from(p.interrupts) << 32),
    );
    super::trace::record(0x14b, last_lba, u64::from(p.fifo_status));
    super::feed();
    if error == 0 { verified_header } else { None }
}
