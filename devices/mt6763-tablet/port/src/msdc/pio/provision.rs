//! One-time installer authority, distinct from diagnostic and runtime leases.
//! Writes the 128 KiB control area first and commits the ownership anchor last.
use super::{Counter, Error, Reader, Registers, WriteProgress};

pub const PROVISION_SECTORS: u32 = 264;
pub struct ProvisioningScope {
    first: u32,
    capacity: u32,
    rca: u16,
    step: u32,
}
impl ProvisioningScope {
    /// Trusted enrollment must verify live GPT identity and authorize discarding
    /// legacy userdata before creating this sole, non-cloneable prefix lease.
    pub fn new(first: u64, capacity: u32, rca: u16) -> Result<Self, Error> {
        let end = first
            .checked_add(u64::from(PROVISION_SECTORS))
            .ok_or(Error::Bounds)?;
        if first < 34
            || !first.is_multiple_of(8)
            || end > u64::from(capacity).saturating_sub(33)
            || rca == 0
        {
            return Err(Error::Bounds);
        }
        Ok(Self {
            first: first as u32,
            capacity,
            rca,
            step: 0,
        })
    }
    pub fn next_sector(&self) -> Option<u32> {
        match self.step {
            0..256 => Some(self.step + 8),
            256..263 => Some(self.step - 255),
            263 => Some(0),
            _ => None,
        }
    }
}
impl Reader {
    pub fn provision_sector(
        &mut self,
        r: &mut impl Registers,
        counter: &mut impl Counter,
        hz: u64,
        scope: &mut ProvisioningScope,
        relative: u32,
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
        if scope.next_sector() != Some(relative) {
            return Err(Error::Bounds);
        }
        // Consume before issuing CMD24. An uncertain write is never retried.
        scope.step += 1;
        self.write_progress = WriteProgress::default();
        let result = self.program(r, counter, hz, scope.rca, scope.first + relative, input);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
}
