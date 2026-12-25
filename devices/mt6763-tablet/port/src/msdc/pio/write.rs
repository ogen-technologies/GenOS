//! Explicit two-sector factory write lease; no full-card writable interface.
use super::{
    ARGUMENT, BLOCKS, Budget, COMMAND, Counter, Error, FIFO_STATUS, INTERRUPTS, RESPONSE, Reader,
    Registers,
};

pub const WRITE_SINGLE_BLOCK: u32 = 0x0200_2898;
pub const SEND_STATUS: u32 = 0x0200_008d;
const TX_DATA: u16 = 0x18;
const R1_ERRORS: u32 = 0xffff_a080;

pub struct DiagnosticWriteScope {
    first: u32,
    capacity: u32,
    rca: u16,
    remaining: u8,
}
impl DiagnosticWriteScope {
    /// The trusted board must first establish ownership of these exact two
    /// adjacent file-data sectors. This constructor is only a bounded lease,
    /// never evidence of ownership or permission to mount an OS volume.
    pub fn new(first: u64, capacity: u32, rca: u16) -> Result<Self, Error> {
        if first < 34 || !first.is_multiple_of(8) || first + 2 > u64::from(capacity) || rca == 0 {
            return Err(Error::Bounds);
        }
        Ok(Self {
            first: first as u32,
            capacity,
            rca,
            remaining: 3,
        })
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WriteProgress {
    pub phase: u8,
    pub transferred: u16,
    pub response: u32,
    pub status_response: u32,
    pub interrupts: u32,
    pub status_queries: u16,
    pub issued: bool,
    pub card_ready: bool,
    pub configuration_restored: bool,
}
impl Reader {
    pub fn write_progress(&self) -> WriteProgress {
        self.write_progress
    }
    pub fn write_sector(
        &mut self,
        r: &mut impl Registers,
        counter: &mut impl Counter,
        hz: u64,
        scope: &mut DiagnosticWriteScope,
        sector: u64,
        input: &[u8; 512],
    ) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Failed);
        }
        if !(1_000_000..=1_000_000_000).contains(&hz) {
            return Err(Error::Invalid);
        }
        let card = self.card.ok_or(Error::Unsupported)?;
        if !self.cache_disabled
            || card.partition_access != 0
            || card.sector_size_code != 0
            || card.sectors <= 0x400000
            || card.sectors != scope.capacity
        {
            return Err(Error::Unsupported);
        }
        if scope.remaining == 0
            || !(u64::from(scope.first)..u64::from(scope.first) + 2).contains(&sector)
        {
            return Err(Error::Bounds);
        }
        self.write_progress = WriteProgress::default();
        scope.remaining -= 1;
        let result = self.program(r, counter, hz, scope.rca, sector as u32, input);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    fn write_status(&mut self, r: &mut impl Registers) -> Result<u32, Error> {
        let status = r.read(INTERRUPTS)?;
        self.write_progress.interrupts |= status;
        Self::decode_status(status)
    }
    pub(super) fn card_status(
        &mut self,
        r: &mut impl Registers,
        counter: &mut impl Counter,
        budget: &mut Budget,
        rca: u16,
    ) -> Result<bool, Error> {
        while r.read(0x3c)? & 3 != 0 {
            budget.poll(counter)?;
            self.write_status(r)?;
        }
        if r.read(INTERRUPTS)? != 0 {
            return Err(Error::HostChanged);
        }
        r.write(ARGUMENT, u32::from(rca) << 16)?;
        r.write(COMMAND, SEND_STATUS)?;
        loop {
            budget.poll(counter)?;
            if self.write_status(r)? & 0x100 != 0 {
                break;
            }
        }
        self.write_progress.status_queries += 1;
        let value = r.read(RESPONSE)?;
        self.write_progress.status_response = value;
        r.write(INTERRUPTS, 0x100)?;
        if value & R1_ERRORS != 0 || !matches!((value >> 9) & 15, 4 | 7) {
            return Err(Error::Response);
        }
        Ok(value & 0x100 != 0 && (value >> 9) & 15 == 4)
    }
    pub(super) fn program(
        &mut self,
        r: &mut impl Registers,
        counter: &mut impl Counter,
        hz: u64,
        rca: u16,
        sector: u32,
        input: &[u8; 512],
    ) -> Result<(), Error> {
        let (cfg, blocks) = Self::idle(r)?;
        let mut budget = Budget {
            start: counter.now(),
            limit: hz * 2,
            polls: 0,
        };
        self.write_progress.phase = 1;
        if !self.card_status(r, counter, &mut budget, rca)? {
            return Err(Error::Busy);
        }
        r.write(BLOCKS, 1)?;
        r.write(ARGUMENT, sector)?;
        self.write_progress.phase = 2;
        self.write_progress.issued = true;
        r.write(COMMAND, WRITE_SINGLE_BLOCK)?;
        loop {
            budget.poll(counter)?;
            if self.write_status(r)? & 0x100 != 0 {
                break;
            }
        }
        let response = r.read(RESPONSE)?;
        self.write_progress.response = response;
        if response & R1_ERRORS != 0 || !matches!((response >> 9) & 15, 4 | 6) {
            return Err(Error::Response);
        }
        r.write(INTERRUPTS, 0x100)?;
        self.write_progress.phase = 3;
        let mut completed = false;
        while self.write_progress.transferred < 512 || !completed {
            budget.poll(counter)?;
            if self.write_status(r)? & 0x1000 != 0 {
                if self.write_progress.transferred != 512 {
                    return Err(Error::Fifo);
                }
                completed = true;
                r.write(INTERRUPTS, 0x1000)?;
            }
            let fifo = r.read(FIFO_STATUS)?;
            if fifo & !0x00ff0000 != 0 || fifo >> 16 > 128 {
                return Err(Error::Fifo);
            }
            if self.write_progress.transferred < 512 && fifo >> 16 <= 124 {
                let at = usize::from(self.write_progress.transferred);
                r.write(
                    TX_DATA,
                    u32::from_le_bytes(input[at..at + 4].try_into().unwrap()),
                )?;
                self.write_progress.transferred += 4;
            }
        }
        self.write_progress.phase = 4;
        while !self.card_status(r, counter, &mut budget, rca)? {
            if self.write_progress.status_queries >= 4096 {
                return Err(Error::Timeout);
            }
            budget.poll(counter)?;
        }
        self.write_progress.card_ready = true;
        self.write_progress.phase = 5;
        if r.read(FIFO_STATUS)? != 0
            || r.read(0)? != cfg
            || r.read(0x10)? != 0
            || r.read(0x98)? & 1 != 0
            || r.read(INTERRUPTS)? != 0
        {
            return Err(Error::HostChanged);
        }
        r.write(BLOCKS, blocks)?;
        if r.read(BLOCKS)? != blocks {
            return Err(Error::HostChanged);
        }
        self.write_progress.configuration_restored = true;
        self.write_progress.phase = 6;
        Ok(())
    }
}
