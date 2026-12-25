//! Bounded PIO transfers. Each writable adapter requires an explicit extent
//! lease from the trusted board; discovering a card never grants ownership.
use zeroize::Zeroize;
mod block;
mod provision;
mod write;
pub use block::{Block, BlockStatistics, VolumeLease};
pub use provision::{PROVISION_SECTORS, ProvisioningScope};
pub use write::{DiagnosticWriteScope, SEND_STATUS, WRITE_SINGLE_BLOCK, WriteProgress};

const COMMAND: u16 = 0x34;
const ARGUMENT: u16 = 0x38;
const RESPONSE: u16 = 0x40;
const BLOCKS: u16 = 0x50;
const INTERRUPTS: u16 = 0x0c;
const FIFO_STATUS: u16 = 0x14;
const FIFO_DATA: u16 = 0x1c;
const OWNED_INTERRUPTS: u32 = 0xd700;
pub const EXT_CSD_COMMAND: u32 = 0x0200_0888;
pub const READ_SINGLE_BLOCK: u32 = 0x0200_0891;

enum ReadCommand {
    Configuration,
    Sector(u32),
}
impl ReadCommand {
    fn words(&self) -> (u32, u32) {
        match *self {
            Self::Configuration => (0, EXT_CSD_COMMAND),
            Self::Sector(sector) => (sector, READ_SINGLE_BLOCK),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Error {
    Transport = 1,
    Unsupported,
    Busy,
    Timeout,
    CommandTimeout,
    CommandCrc,
    Response,
    DataTimeout,
    DataCrc,
    Fifo,
    Geometry,
    Failed,
    HostChanged,
    Invalid,
    Bounds,
}
impl From<super::Error> for Error {
    fn from(_: super::Error) -> Self {
        Self::Transport
    }
}
pub trait Registers: super::Registers {
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error>;
}
pub trait Counter {
    fn now(&mut self) -> u64;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CardInfo {
    pub sectors: u32,
    pub revision: u8,
    pub bus_width: u8,
    pub timing: u8,
    pub partition_access: u8,
    pub sector_size_code: u8,
}
impl CardInfo {
    /// Unvalidated register values for factory diagnostics. A register value
    /// of zero does not establish the physical bus width or current timing.
    pub fn inspect(bytes: &[u8; 512]) -> Self {
        Self {
            sectors: u32::from_le_bytes([bytes[212], bytes[213], bytes[214], bytes[215]]),
            revision: bytes[192],
            bus_width: bytes[183],
            timing: bytes[185],
            partition_access: bytes[179] & 7,
            sector_size_code: bytes[61],
        }
    }
    pub fn decode(bytes: &[u8; 512]) -> Result<Self, Error> {
        let value = Self::inspect(bytes);
        if !(3..=8).contains(&value.revision)
            || value.sectors < 4096
            || value.sectors == u32::MAX
            || !matches!(value.bus_width & 0x7f, 0..=2 | 5 | 6)
            || value.timing & 15 > 3
            || value.timing >> 4 > 4
            || value.sector_size_code > 1
        {
            return Err(Error::Geometry);
        }
        Ok(value)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub phase: u8,
    pub transferred: u16,
    pub response: u32,
    pub interrupts: u32,
    pub fifo_status: u32,
    pub configuration_restored: bool,
}
#[derive(Default)]
pub struct Reader {
    failed: bool,
    progress: Progress,
    card: Option<CardInfo>,
    cache_disabled: bool,
    write_progress: WriteProgress,
}
struct Budget {
    start: u64,
    limit: u64,
    polls: u32,
}
impl Budget {
    fn poll(&mut self, counter: &mut impl Counter) -> Result<(), Error> {
        self.polls += 1;
        if self.polls > 200_000 || counter.now().wrapping_sub(self.start) > self.limit {
            Err(Error::Timeout)
        } else {
            Ok(())
        }
    }
}
impl Reader {
    pub fn progress(&self) -> Progress {
        self.progress
    }
    /// Read 512 card configuration bytes. The
    /// temporary bytes are erased on every path; only geometry is returned.
    pub fn read_info(
        &mut self,
        r: &mut impl Registers,
        counter: &mut impl Counter,
        hz: u64,
    ) -> Result<CardInfo, Error> {
        self.read_info_observed(r, counter, hz, |_| {})
    }
    /// The trusted factory observer receives only a full, CRC-checked payload
    /// after controller configuration was restored, even if its layout is new.
    /// It never receives a partial or failed card transaction.
    pub fn read_info_observed(
        &mut self,
        r: &mut impl Registers,
        counter: &mut impl Counter,
        hz: u64,
        mut observe: impl FnMut(&[u8; 512]),
    ) -> Result<CardInfo, Error> {
        if self.failed {
            return Err(Error::Failed);
        }
        if !(1_000_000..=1_000_000_000).contains(&hz) {
            return Err(Error::Invalid);
        }
        self.progress = Progress::default();
        self.cache_disabled = false;
        let mut bytes = [0; 512];
        let result = self
            .transfer(r, counter, hz, ReadCommand::Configuration, &mut bytes)
            .and_then(|()| {
                observe(&bytes);
                CardInfo::decode(&bytes)
            });
        self.cache_disabled = result.is_ok() && bytes[33] == 0;
        bytes.zeroize();
        self.card = result.as_ref().ok().copied();
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    /// Read-only, sector-addressed user-area access. Initialization must have
    /// succeeded on this reader; externally constructed CardInfo cannot grant
    /// access. Other hardware partitions and native 4 KiB sectors are refused.
    pub fn read_sector(
        &mut self,
        r: &mut impl Registers,
        counter: &mut impl Counter,
        hz: u64,
        sector: u64,
        output: &mut [u8; 512],
    ) -> Result<(), Error> {
        output.zeroize();
        if self.failed {
            return Err(Error::Failed);
        }
        if !(1_000_000..=1_000_000_000).contains(&hz) {
            return Err(Error::Invalid);
        }
        let card = self.card.ok_or(Error::Unsupported)?;
        if card.partition_access != 0 || card.sector_size_code != 0 || card.sectors <= 0x400000 {
            return Err(Error::Unsupported);
        }
        if sector >= u64::from(card.sectors) {
            return Err(Error::Bounds);
        }
        let sector = u32::try_from(sector).map_err(|_| Error::Bounds)?;
        self.progress = Progress::default();
        let result = self.transfer(r, counter, hz, ReadCommand::Sector(sector), output);
        if result.is_err() {
            output.zeroize();
            self.failed = true;
        }
        result
    }
    fn status(&mut self, r: &mut impl Registers) -> Result<u32, Error> {
        let status = r.read(INTERRUPTS)?;
        self.progress.interrupts |= status;
        Self::decode_status(status)
    }
    fn decode_status(status: u32) -> Result<u32, Error> {
        if status & !OWNED_INTERRUPTS != 0 {
            return Err(Error::HostChanged);
        }
        for (bit, error) in [
            (0x200, Error::CommandTimeout),
            (0x400, Error::CommandCrc),
            (0x4000, Error::DataTimeout),
            (0x8000, Error::DataCrc),
        ] {
            if status & bit != 0 {
                return Err(error);
            }
        }
        Ok(status)
    }
    fn transfer(
        &mut self,
        r: &mut impl Registers,
        counter: &mut impl Counter,
        hz: u64,
        command: ReadCommand,
        bytes: &mut [u8; 512],
    ) -> Result<(), Error> {
        let mut budget = Budget {
            start: counter.now(),
            limit: hz / 5,
            polls: 0,
        };
        let (cfg, previous_blocks) = Self::idle(r)?;
        self.progress.phase = 1;
        let (argument, command) = command.words();
        r.write(BLOCKS, 1)?;
        r.write(ARGUMENT, argument)?;
        self.progress.phase = 2;
        r.write(COMMAND, command)?;
        loop {
            budget.poll(counter)?;
            if self.status(r)? & 0x100 != 0 {
                break;
            }
        }
        self.progress.phase = 3;
        self.progress.response = r.read(RESPONSE)?;
        let response = self.progress.response;
        if response & 0xfff9_a080 != 0
            || response & 0x100 == 0
            || !matches!((response >> 9) & 15, 4 | 5)
        {
            return Err(Error::Response);
        }
        r.write(INTERRUPTS, 0x100)?;
        self.progress.phase = 4;
        let mut complete = false;
        while self.progress.transferred < 512 || !complete {
            budget.poll(counter)?;
            let status = self.status(r)?;
            if status & 0x1000 != 0 {
                complete = true;
                r.write(INTERRUPTS, 0x1000)?;
            }
            let fifo = r.read(FIFO_STATUS)?;
            self.progress.fifo_status = fifo;
            let available = fifo & 255;
            if fifo & !255 != 0 || available > 128 {
                return Err(Error::Fifo);
            }
            if available >= 4 && self.progress.transferred < 512 {
                let at = usize::from(self.progress.transferred);
                bytes[at..at + 4].copy_from_slice(&r.read(FIFO_DATA)?.to_le_bytes());
                self.progress.transferred += 4;
            } else if complete && (available != 0 || self.progress.transferred != 512) {
                return Err(Error::Fifo);
            }
        }
        self.progress.phase = 5;
        while r.read(0x3c)? & 3 != 0 {
            budget.poll(counter)?;
            self.status(r)?;
        }
        // Restoring a count is safe only after this one-block read completed.
        // A failed transfer latches closed and leaves recovery to board reset.
        self.progress.fifo_status = r.read(FIFO_STATUS)?;
        if self.progress.fifo_status != 0
            || r.read(0)? != cfg
            || r.read(0x10)? != 0
            || r.read(0x98)? & 1 != 0
        {
            return Err(Error::HostChanged);
        }
        r.write(BLOCKS, previous_blocks)?;
        if r.read(BLOCKS)? != previous_blocks {
            return Err(Error::HostChanged);
        }
        self.progress.configuration_restored = true;
        Ok(())
    }
    fn idle(r: &mut impl Registers) -> Result<(u32, u32), Error> {
        let snapshot = super::Snapshot::capture(r)?;
        let cfg = snapshot.words()[0];
        // Keep the inherited clock, timing, width, PIO mode and IRQ mask.
        // Never wake an unclocked host or switch a DMA engine into PIO.
        if !snapshot.command_candidate()
            || cfg & 0x8d != 0x89
            || snapshot.words()[6] & 0x30000 != 0x20000
        {
            return Err(Error::Unsupported);
        }
        if snapshot.words()[3..6] != [0, 0, 0] {
            return Err(Error::Busy);
        }
        let previous_blocks = r.read(BLOCKS)?;
        if previous_blocks > 0xffff {
            return Err(Error::Unsupported);
        }
        Ok((cfg, previous_blocks))
    }
}
