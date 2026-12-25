//! BOT/SCSI owner, LUN0 only. No speculative disk probing or write retry.
use super::{
    controller::Controller,
    protocol::{self, Error},
    with_controller,
};
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE, validate_block_range};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VolumePolicy {
    /// Exact xHCI root port and hub route string from the BSP qualification.
    pub root_port: u8,
    pub route: u32,
    pub vendor: u16,
    pub product: u16,
    /// Raw device sectors including the read-only routing marker at sector0.
    pub sectors: u64,
    pub identity: [u8; 16],
}
impl VolumePolicy {
    pub fn validate(self) -> Result<Self, DeviceError> {
        if self.root_port == 0
            || self.root_port > 32
            || self.route & !0xfffff != 0
            || self.vendor == 0
            || self.product == 0
            || self.sectors < 2
            || self.sectors > u64::from(u32::MAX)
            || self.identity == [0; 16]
        {
            return Err(DeviceError::Bounds);
        }
        Ok(self)
    }
}
pub struct Block {
    slot: usize,
    sectors: u64,
    failed: bool,
    generation: u32,
}
impl Block {
    /// May be called only by the BSP with the qualified external volume policy.
    /// Neither a signature nor this marker grants physical installation rights.
    pub fn init(policy: VolumePolicy) -> Result<Self, DeviceError> {
        let policy = policy.validate()?;
        with_controller(|controller| {
            let mut candidate = None;
            for (index, s) in controller.slots.iter().enumerate() {
                if s.root == policy.root_port
                    && s.route == policy.route
                    && s.vendor == policy.vendor
                    && s.product == policy.product
                    && s.storage
                        .is_some_and(|v| v.online && !v.claimed && v.sectors == policy.sectors)
                    && candidate.replace(index).is_some()
                {
                    return Err(DeviceError::Unavailable);
                }
            }
            let slot = candidate.ok_or(DeviceError::Unavailable)?;
            let mut marker = [0u8; 512];
            let cdb = protocol::block_cdb(false, 0, 512, policy.sectors)
                .map_err(|_| DeviceError::Bounds)?;
            controller
                .scsi(slot, &cdb, &mut marker, true)
                .map_err(map_error)?;
            protocol::volume_marker(&marker, policy.identity, policy.sectors)
                .map_err(|_| DeviceError::Unavailable)?;
            marker.fill(0);
            // Establish that SYNCHRONIZE CACHE is implemented, with IMMED=0.
            // A successful write alone must never be advertised as durability.
            controller
                .scsi(slot, &[0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0], &mut [], false)
                .map_err(map_error)?;
            let storage = controller.slots[slot]
                .storage
                .as_mut()
                .ok_or(DeviceError::Unavailable)?;
            storage.claim_generation = storage
                .claim_generation
                .checked_add(1)
                .ok_or(DeviceError::Unavailable)?;
            storage.claimed = true;
            let generation = storage.claim_generation;
            Ok(Self {
                slot,
                sectors: policy.sectors - 1,
                failed: false,
                generation,
            })
        })
        .ok_or(DeviceError::Unavailable)?
    }
    fn read(&mut self, sector: u64, output: &mut [u8]) -> Result<(), DeviceError> {
        validate_block_range(sector, output.len(), self.sectors)?;
        if self.failed {
            return Err(DeviceError::Unavailable);
        }
        let result = with_controller(|c| {
            for (i, bytes) in output.chunks_mut(protocol::TRANSFER_BYTES).enumerate() {
                let raw = sector + 1 + (i * protocol::TRANSFER_BYTES / 512) as u64;
                let cdb = protocol::block_cdb(false, raw, bytes.len(), self.sectors + 1)
                    .map_err(|_| DeviceError::Bounds)?;
                c.scsi(self.slot, &cdb, bytes, true).map_err(map_error)?;
            }
            Ok(())
        })
        .unwrap_or(Err(DeviceError::Unavailable));
        if result.is_err() {
            output.fill(0);
            self.failed = true
        }
        result
    }
    fn write(&mut self, sector: u64, input: &[u8]) -> Result<(), DeviceError> {
        validate_block_range(sector, input.len(), self.sectors)?;
        if self.failed {
            return Err(DeviceError::Unavailable);
        }
        let mut staging = [0u8; protocol::TRANSFER_BYTES];
        let result = with_controller(|c| {
            for (i, bytes) in input.chunks(protocol::TRANSFER_BYTES).enumerate() {
                staging[..bytes.len()].copy_from_slice(bytes);
                let raw = sector + 1 + (i * protocol::TRANSFER_BYTES / 512) as u64;
                let cdb = protocol::block_cdb(true, raw, bytes.len(), self.sectors + 1)
                    .map_err(|_| DeviceError::Bounds)?;
                c.scsi(self.slot, &cdb, &mut staging[..bytes.len()], false)
                    .map_err(map_error)?;
            }
            Ok(())
        })
        .unwrap_or(Err(DeviceError::Unavailable));
        staging.fill(0);
        if result.is_err() {
            self.failed = true
        }
        result
    }
}
impl Drop for Block {
    fn drop(&mut self) {
        if self.failed {
            return;
        }
        with_controller(|c| {
            if c.online
                && let Some(storage) = c.slots[self.slot].storage.as_mut()
                && storage.online
                && storage.claimed
                && storage.claim_generation == self.generation
            {
                storage.claimed = false
            }
        });
    }
}
impl BlockDevice for Block {
    fn sector_count(&self) -> u64 {
        self.sectors
    }
    fn read_sector(
        &mut self,
        sector: u64,
        output: &mut [u8; SECTOR_SIZE],
    ) -> Result<(), DeviceError> {
        self.read(sector, output)
    }
    fn write_sector(&mut self, sector: u64, input: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        self.write(sector, input)
    }
    fn read_sectors(&mut self, sector: u64, output: &mut [u8]) -> Result<(), DeviceError> {
        self.read(sector, output)
    }
    fn write_sectors(&mut self, sector: u64, input: &[u8]) -> Result<(), DeviceError> {
        self.write(sector, input)
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        if self.failed {
            return Err(DeviceError::Unavailable);
        }
        let result = with_controller(|c| {
            c.scsi(
                self.slot,
                &[0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                &mut [],
                false,
            )
            .map_err(map_error)
        })
        .unwrap_or(Err(DeviceError::Unavailable));
        if result.is_err() {
            self.failed = true
        }
        result
    }
}
fn map_error(e: Error) -> DeviceError {
    match e {
        Error::Limit | Error::Invalid => DeviceError::Bounds,
        Error::Unsupported => DeviceError::Unavailable,
        _ => DeviceError::Failed,
    }
}
impl Controller {
    pub(super) fn scsi(
        &mut self,
        slot: usize,
        cdb: &[u8],
        bytes: &mut [u8],
        input: bool,
    ) -> protocol::Result<()> {
        if !self.online || slot == 0 || slot >= self.slots.len() {
            return Err(Error::Transport);
        }
        let storage = self.slots[slot]
            .storage
            .as_mut()
            .ok_or(Error::Unsupported)?;
        if !storage.online {
            return Err(Error::Transport);
        }
        storage.tag = storage.tag.checked_add(1).ok_or(Error::Limit)?;
        let tag = storage.tag;
        let bulk_in = storage.input;
        let bulk_out = storage.output;
        let mut cbw = protocol::cbw(tag, bytes.len() as u32, input, cdb)?;
        let result = (|| {
            if self
                .bulk(slot, bulk_out, &mut cbw, false)
                .map_err(|_| Error::Transport)?
                != 31
            {
                return Err(Error::Transport);
            }
            let actual = if bytes.is_empty() {
                0
            } else {
                self.bulk(slot, if input { bulk_in } else { bulk_out }, bytes, input)
                    .map_err(|_| Error::Transport)?
            };
            let mut csw = [0u8; 13];
            if self
                .bulk(slot, bulk_in, &mut csw, true)
                .map_err(|_| Error::Transport)?
                != 13
            {
                return Err(Error::Transport);
            }
            protocol::csw(&csw, tag, bytes.len() as u32, actual)
        })();
        if result == Err(Error::Transport) {
            // A partial/ambiguous write cannot be retried. BOT reset recovery
            // is not a proof of durability: retire the controller instead of
            // exposing potentially stale endpoints or reusing DMA buffers.
            self.retire();
        }
        result
    }
    pub(super) fn storage_init(&mut self, slot: usize) -> Result<(), &'static str> {
        // TUR may report initial UNIT ATTENTION, which is a completed failed
        // command (not an uncertain transfer). One REQUEST SENSE + one retry
        // is admitted for readiness only; writes are never retried.
        if self.scsi(slot, &[0; 6], &mut [], false) == Err(Error::Command) {
            let mut sense = [0u8; 18];
            self.scsi(slot, &[3, 0, 0, 0, 18, 0], &mut sense, true)
                .map_err(|_| "USB SCSI REQUEST SENSE")?;
            self.scsi(slot, &[0; 6], &mut [], false)
                .map_err(|_| "USB SCSI not ready")?;
        }
        let mut inquiry = [0u8; 36];
        self.scsi(slot, &[0x12, 0, 0, 0, 36, 0], &mut inquiry, true)
            .map_err(|_| "USB SCSI INQUIRY failed")?;
        if inquiry[0] & 31 != 0 || inquiry[0] & 0xe0 != 0 {
            return Err("USB SCSI is not an online direct-access device");
        }
        let mut capacity = [0u8; 8];
        self.scsi(
            slot,
            &[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            &mut capacity,
            true,
        )
        .map_err(|_| "USB SCSI capacity failed")?;
        let sectors = protocol::capacity10(&capacity)
            .map_err(|_| "USB requires512byte sectors and capacity<2TiB")?;
        self.slots[slot]
            .storage
            .as_mut()
            .ok_or("USB storage disappeared")?
            .sectors = sectors;
        Ok(())
    }
}
