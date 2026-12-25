//! Factory-only two-sector file test; never an OS volume or raw-card write API.
use super::storage_survey::Registers;
use ogen_device_lab_agent::{
    storage::{Crc32, Header},
    storage_fixture::Fixture,
};
use ogen_t40_port::msdc::pio;

#[used]
static DATA: &[u8] = include_bytes!(env!("GEN_OS_STORAGE_FIXTURE"));
#[used]
static WRITE_MODE: &[u8] = if match option_env!("OGEN_T40_STORAGE_WRITE") {
    Some(value) => value.len() == 1 && value.as_bytes()[0] == b'1',
    None => false,
} {
    b"OGEN_NATIVE_WRITE_ENABLED_V1"
} else {
    b"OGEN_NATIVE_WRITE_DISABLED_V1"
};
struct Context<'a, C> {
    reader: &'a mut pio::Reader,
    registers: &'a mut Registers,
    counter: &'a mut C,
    start: u64,
    phase: u64,
    flags: u64,
    reads: u64,
    writes: u64,
    ready: u64,
    restored: u64,
    attempts: u64,
}
impl<C: pio::Counter> Context<'_, C> {
    fn budget(&mut self) -> Result<(), u64> {
        super::feed();
        if self.counter.now().wrapping_sub(self.start) > super::super::HZ * 8 {
            Err(0x200)
        } else {
            Ok(())
        }
    }
    fn read(&mut self, lba: u64, bytes: &mut [u8; 512]) -> Result<(), u64> {
        self.budget()?;
        self.reader
            .read_sector(self.registers, self.counter, super::super::HZ, lba, bytes)
            .map_err(|e| e as u64)?;
        self.reads += 1;
        Ok(())
    }
    fn write(
        &mut self,
        scope: &mut pio::DiagnosticWriteScope,
        lba: u64,
        bytes: &[u8; 512],
    ) -> Result<(), u64> {
        self.budget()?;
        self.attempts += 1;
        self.reader
            .write_sector(
                self.registers,
                self.counter,
                super::super::HZ,
                scope,
                lba,
                bytes,
            )
            .map_err(|e| e as u64)?;
        self.writes += 1;
        let p = self.reader.write_progress();
        self.ready += u64::from(p.card_ready);
        self.restored += u64::from(p.configuration_restored);
        Ok(())
    }
    fn execute(&mut self, f: &Fixture, header: Header) -> Result<(), u64> {
        self.phase = 1;
        let mut bytes = [0u8; 512];
        let entry = f.entry_sector(header).map_err(|e| 0x300 + e as u64)?;
        self.read(entry, &mut bytes)?;
        f.check_entry(header, &bytes)
            .map_err(|e| 0x300 + e as u64)?;
        // The cache provider is specific to this board/installed-OS adapter.
        // No such partition name is assumed by the portable fixture protocol.
        let at = ((f.entry_index() - 1) % 4) as usize * 128;
        if &bytes[at + 56..at + 66] != b"c\0a\0c\0h\0e\0"
            || bytes[at + 66..at + 128].iter().any(|b| *b != 0)
        {
            return Err(0x302);
        }
        self.flags |= 1;
        self.read(f.first_write(), &mut bytes)?;
        f.check_preimage(false, &bytes)
            .map_err(|e| 0x300 + e as u64)?;
        self.flags |= 2;
        self.read(f.second_write(), &mut bytes)?;
        f.check_preimage(true, &bytes)
            .map_err(|e| 0x300 + e as u64)?;
        self.flags |= 4;
        let mut scope = pio::DiagnosticWriteScope::new(f.first_write(), f.capacity(), f.rca())
            .map_err(|e| e as u64)?;
        self.registers.allow_fixture(f).map_err(|e| e as u64)?;
        self.phase = 2;
        let original = f.initial_sector(false);
        let pattern = original.map(|b| b ^ 0xa5);
        self.write(&mut scope, f.first_write(), &pattern)?;
        self.read(f.first_write(), &mut bytes)?;
        if bytes != pattern {
            return Err(0x401);
        }
        self.flags |= 8;
        self.phase = 3;
        self.write(&mut scope, f.first_write(), &original)?;
        self.read(f.first_write(), &mut bytes)?;
        if bytes != original {
            return Err(0x402);
        }
        self.flags |= 16;
        self.phase = 4;
        let marker = f.initial_sector(true).map(|b| b ^ 0x3c);
        self.write(&mut scope, f.second_write(), &marker)?;
        self.read(f.second_write(), &mut bytes)?;
        if bytes != marker {
            return Err(0x403);
        }
        self.flags |= 32;
        self.phase = 5;
        Ok(())
    }
}
pub(super) fn run(
    reader: &mut pio::Reader,
    registers: &mut Registers,
    counter: &mut impl pio::Counter,
    header: Header,
    sectors: u32,
) {
    core::hint::black_box(WRITE_MODE);
    super::trace::record(0x170, 0, 255);
    let f = match Fixture::parse(DATA) {
        Ok(f) if f.capacity() == sectors => f,
        _ => {
            super::trace::record(0x170, 0, 0x300);
            return;
        }
    };
    super::trace::record(0x171, f.first_write(), f.second_write());
    let original = f.initial_sector(false);
    let second = f.initial_sector(true);
    super::trace::record(
        0x172,
        u64::from(Crc32::digest(&original)) | (u64::from(Crc32::digest(&second)) << 32),
        u64::from(Crc32::digest(&original.map(|b| b ^ 0xa5)))
            | (u64::from(Crc32::digest(&second.map(|b| b ^ 0x3c))) << 32),
    );
    let start = counter.now();
    let mut ctx = Context {
        reader,
        registers,
        counter,
        start,
        phase: 0,
        flags: 0,
        reads: 0,
        writes: 0,
        ready: 0,
        restored: 0,
        attempts: 0,
    };
    let result = ctx.execute(&f, header);
    ctx.registers.close_fixture();
    super::trace::record(0x170, ctx.phase, result.err().unwrap_or(0));
    super::trace::record(0x173, ctx.flags, ctx.writes);
    super::trace::record(0x174, ctx.ready, ctx.restored);
    let p = ctx.reader.write_progress();
    super::trace::record(
        0x175,
        u64::from(p.phase)
            | (u64::from(p.transferred) << 16)
            | (u64::from(p.issued) << 32)
            | (u64::from(p.card_ready) << 33)
            | (u64::from(p.configuration_restored) << 34),
        u64::from(p.response) | (u64::from(p.status_response) << 32),
    );
    super::trace::record(0x176, u64::from(p.interrupts), u64::from(p.status_queries));
    super::trace::record(0x177, ctx.reads, ctx.attempts);
    super::feed();
}
