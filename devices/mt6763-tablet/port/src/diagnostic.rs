//! Bounded boot milestones, retained alongside the latest animation progress.
//! Encoding reuses the neutral RAM-console format. No allocation, I/O or MMIO.
// The observed full-system prefix plus four complete metrology windows and
// ordered power/Recovery milestones needs more than the old 160 slots.
// +32 slots: +768 B static records, +2496 B bounded encoding scratch; 14988 B
// console remains below the existing 16 KiB USB bound. No private data/pixels.
pub const CAPACITY: usize = 192;
const HEADER_BYTES: usize = 12;
const BODY_BYTES: usize = gen_boot::trace::RECORD_BYTES - HEADER_BYTES;
pub const CONSOLE_BYTES: usize = HEADER_BYTES + CAPACITY * BODY_BYTES;
const _: () = assert!(CONSOLE_BYTES <= 0x40000);
const _: () = assert!(CONSOLE_BYTES <= ogen_lab_protocol::MAX_REPORT);

#[derive(Clone, Copy)]
struct Record {
    stage: u32,
    a: u64,
    b: u64,
}

pub struct Log {
    records: [Record; CAPACITY],
    length: usize,
}

/// One changed line and the current console header. The BSP invalidates the
/// signature, writes this bounded patch, then publishes the signature last.
/// Encoding the full history remains a terminal snapshot operation only.
pub struct Update {
    offset: usize,
    encoded: [u8; gen_boot::trace::RECORD_BYTES],
}
impl Update {
    pub const fn offset(&self) -> usize {
        self.offset
    }
    pub fn body(&self) -> &[u8] {
        &self.encoded[HEADER_BYTES..]
    }
    pub fn header(&self) -> &[u8] {
        &self.encoded[4..HEADER_BYTES]
    }
}

impl Default for Log {
    fn default() -> Self {
        Self::new()
    }
}

impl Log {
    pub const fn new() -> Self {
        Self {
            records: [Record {
                stage: 0,
                a: 0,
                b: 0,
            }; CAPACITY],
            length: 0,
        }
    }

    /// Fresh terminal report: nonce plus typed numeric fault only. Never copy
    /// a live service, a possibly borrowed trace log, panic text or pixels.
    pub fn fatal(session: [u8; 16], fault: gen_hal::Fault) -> Self {
        let mut report = Self::new();
        report.record(
            1,
            u64::from_le_bytes(session[..8].try_into().unwrap()),
            u64::from_le_bytes(session[8..].try_into().unwrap()),
        );
        match fault {
            gen_hal::Fault::BootContract => report.record(0xe0, 1, 0),
            gen_hal::Fault::MappedBootContract => report.record(0xe0, 2, 0),
            gen_hal::Fault::Panic {
                source,
                line,
                column,
            } => report.record(0xe3, source, u64::from(line) << 32 | u64::from(column)),
            gen_hal::Fault::Exception {
                syndrome,
                pc,
                address,
            } => {
                report.record(0xe1, syndrome, pc);
                report.record(0xe2, address, 0);
            }
        }
        report
    }

    /// Consecutive animation progress replaces itself. On exhaustion the first
    /// milestones survive and only the final slot follows the latest event.
    pub fn record(&mut self, stage: u32, a: u64, b: u64) {
        let _ = self.record_update(stage, a, b);
    }

    pub fn record_update(&mut self, stage: u32, a: u64, b: u64) -> Update {
        // Progress and contact counters are state samples, not boot history.
        // Interleaving them must not consume the entire milestone budget.
        if matches!(
            stage,
            0x31 | 0xa4 | 0x100 | 0x101 | 0x103 | 0x104 | 0x110..=0x114 | 0x180
                | 0x1b0..=0x1b4 | 0x1c0..=0x1c4
        ) && let Some(index) = self.records[..self.length]
            .iter()
            .position(|record| record.stage == stage)
        {
            self.records[index] = Record { stage, a, b };
            return self.update(index);
        }
        let replace = self.length == CAPACITY
            || (stage == 0x31 && self.length > 0 && self.records[self.length - 1].stage == stage);
        let index = if replace {
            self.length - 1
        } else {
            self.length += 1;
            self.length - 1
        };
        self.records[index] = Record { stage, a, b };
        self.update(index)
    }

    fn update(&self, index: usize) -> Update {
        let record = self.records[index];
        let mut encoded = gen_boot::trace::record(record.stage, record.a, record.b);
        let size = (self.length * BODY_BYTES) as u32;
        encoded[4..8].copy_from_slice(&size.to_le_bytes());
        encoded[8..12].copy_from_slice(&size.to_le_bytes());
        Update {
            offset: HEADER_BYTES + index * BODY_BYTES,
            encoded,
        }
    }

    pub fn encode(&self) -> Console {
        let mut result = Console {
            bytes: [0; CONSOLE_BYTES],
            length: HEADER_BYTES + self.length * BODY_BYTES,
        };
        let size = (self.length * BODY_BYTES) as u32;
        result.bytes[..4].copy_from_slice(&gen_boot::trace::SIGNATURE.to_le_bytes());
        result.bytes[4..8].copy_from_slice(&size.to_le_bytes());
        result.bytes[8..12].copy_from_slice(&size.to_le_bytes());
        for (index, record) in self.records[..self.length].iter().enumerate() {
            let encoded = gen_boot::trace::record(record.stage, record.a, record.b);
            let offset = HEADER_BYTES + index * BODY_BYTES;
            result.bytes[offset..offset + BODY_BYTES].copy_from_slice(&encoded[HEADER_BYTES..]);
        }
        result
    }
}

pub struct Console {
    bytes: [u8; CONSOLE_BYTES],
    length: usize,
}

impl Console {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }
}
