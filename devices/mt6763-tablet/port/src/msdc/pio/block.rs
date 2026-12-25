//! Relative sector addressing over an explicitly owned extent. This module
//! cannot discover, format or select a partition and never enables card cache.
use super::{Budget, Counter, Error, Reader, Registers, WriteProgress};
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE, validate_block_range};
use zeroize::Zeroize;

/// Non-cloneable authority supplied by trusted BSP provisioning. The caller
/// must prove exclusive ownership first (partition handoff or an immutable
/// disposable file for one factory boot). Bounds alone are not that proof.
pub struct VolumeLease {
    first: u32,
    count: u32,
    capacity: u32,
    rca: u16,
    remaining: u32,
}
impl VolumeLease {
    pub fn new(
        first: u64,
        count: u64,
        capacity: u32,
        rca: u16,
        writes: u32,
    ) -> Result<Self, Error> {
        let end = first.checked_add(count).ok_or(Error::Bounds)?;
        if first < 34
            || !first.is_multiple_of(8)
            || count < 288
            || !count.is_multiple_of(8)
            || end > u64::from(capacity).saturating_sub(33)
            || rca == 0
            || writes == 0
        {
            return Err(Error::Bounds);
        }
        Ok(Self {
            first: first as u32,
            count: count as u32,
            capacity,
            rca,
            remaining: writes,
        })
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlockStatistics {
    pub reads: u64,
    pub writes: u64,
    pub flushes: u64,
}
pub struct Block<R, C> {
    reader: Reader,
    registers: R,
    counter: C,
    hz: u64,
    lease: VolumeLease,
    statistics: BlockStatistics,
}
fn device_error(error: Error) -> DeviceError {
    match error {
        Error::Bounds | Error::Invalid => DeviceError::Bounds,
        Error::Timeout | Error::CommandTimeout | Error::DataTimeout => DeviceError::Timeout,
        Error::Unsupported => DeviceError::Unavailable,
        _ => DeviceError::Failed,
    }
}
impl<R: Registers, C: Counter> Block<R, C> {
    /// Takes the sole reader/controller lease. A successful EXT_CSD read on
    /// this reader, 512-byte user sectors and disabled card cache are mandatory.
    pub fn new(
        reader: Reader,
        registers: R,
        counter: C,
        hz: u64,
        lease: VolumeLease,
    ) -> Result<Self, Error> {
        if !(1_000_000..=1_000_000_000).contains(&hz) {
            return Err(Error::Invalid);
        }
        let card = reader.card.ok_or(Error::Unsupported)?;
        if reader.failed
            || !reader.cache_disabled
            || card.sectors != lease.capacity
            || card.sectors <= 0x400000
            || card.partition_access != 0
            || card.sector_size_code != 0
        {
            return Err(Error::Unsupported);
        }
        Ok(Self {
            reader,
            registers,
            counter,
            hz,
            lease,
            statistics: BlockStatistics::default(),
        })
    }
    pub fn statistics(&self) -> BlockStatistics {
        self.statistics
    }
    fn range(&self, sector: u64, bytes: usize) -> Result<(), DeviceError> {
        if self.reader.failed {
            return Err(DeviceError::Failed);
        }
        validate_block_range(sector, bytes, u64::from(self.lease.count))
    }
    fn absolute(&self, sector: u64) -> u64 {
        u64::from(self.lease.first) + sector
    }
    fn durable(&mut self) -> Result<(), Error> {
        // Every CMD24 already waits for TRAN + READY. A commit barrier checks
        // the card again and requires the inherited host to remain quiescent.
        let before = Reader::idle(&mut self.registers)?;
        let mut budget = Budget {
            start: self.counter.now(),
            limit: self.hz * 2,
            polls: 0,
        };
        if !self.reader.card_status(
            &mut self.registers,
            &mut self.counter,
            &mut budget,
            self.lease.rca,
        )? || Reader::idle(&mut self.registers)? != before
        {
            return Err(Error::HostChanged);
        }
        Ok(())
    }
}
impl<R: Registers, C: Counter> BlockDevice for Block<R, C> {
    fn sector_count(&self) -> u64 {
        u64::from(self.lease.count)
    }
    fn read_sector(
        &mut self,
        sector: u64,
        output: &mut [u8; SECTOR_SIZE],
    ) -> Result<(), DeviceError> {
        output.zeroize();
        self.range(sector, SECTOR_SIZE)?;
        let absolute = self.absolute(sector);
        self.reader
            .read_sector(
                &mut self.registers,
                &mut self.counter,
                self.hz,
                absolute,
                output,
            )
            .map_err(device_error)?;
        self.statistics.reads += 1;
        Ok(())
    }
    fn read_sectors(&mut self, sector: u64, output: &mut [u8]) -> Result<(), DeviceError> {
        output.zeroize();
        self.range(sector, output.len())?;
        for (index, bytes) in output.chunks_exact_mut(SECTOR_SIZE).enumerate() {
            if let Err(error) = self.read_sector(sector + index as u64, bytes.try_into().unwrap()) {
                output.zeroize();
                return Err(error);
            }
        }
        Ok(())
    }
    fn write_sector(&mut self, sector: u64, input: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        self.range(sector, SECTOR_SIZE)?;
        if self.lease.remaining == 0 {
            self.reader.failed = true;
            return Err(DeviceError::ReadOnly);
        }
        self.lease.remaining -= 1;
        self.reader.write_progress = WriteProgress::default();
        let absolute = self.absolute(sector) as u32;
        if let Err(error) = self.reader.program(
            &mut self.registers,
            &mut self.counter,
            self.hz,
            self.lease.rca,
            absolute,
            input,
        ) {
            self.reader.failed = true;
            return Err(device_error(error));
        }
        self.statistics.writes += 1;
        Ok(())
    }
    fn write_sectors(&mut self, sector: u64, input: &[u8]) -> Result<(), DeviceError> {
        self.range(sector, input.len())?;
        if input.len() / SECTOR_SIZE > self.lease.remaining as usize {
            return Err(DeviceError::ReadOnly);
        }
        for (index, bytes) in input.chunks_exact(SECTOR_SIZE).enumerate() {
            self.write_sector(sector + index as u64, bytes.try_into().unwrap())?;
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        if self.reader.failed {
            return Err(DeviceError::Failed);
        }
        if let Err(error) = self.durable() {
            self.reader.failed = true;
            return Err(device_error(error));
        }
        self.statistics.flushes += 1;
        Ok(())
    }
}
