//! Platform-neutral persistent storage, entropy and packet transport contracts.
pub const SECTOR_SIZE: usize = 512;
/// Board-provided interface addressing, independent of the service endpoint.
/// Physical devices can return no configuration until their network is ready.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NetworkRoute {
    pub address: [u8; 4],
    pub prefix: u8,
    pub gateway: [u8; 4],
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeviceError {
    Unavailable,
    Bounds,
    Timeout,
    ReadOnly,
    Failed,
}
/// Validate the entire transfer before issuing any I/O, including on adapters
/// that implement the portable sector-by-sector fallback. Empty ranges are OK.
pub fn validate_block_range(sector: u64, bytes: usize, capacity: u64) -> Result<(), DeviceError> {
    if !bytes.is_multiple_of(SECTOR_SIZE) {
        return Err(DeviceError::Bounds);
    }
    let count = u64::try_from(bytes / SECTOR_SIZE).map_err(|_| DeviceError::Bounds)?;
    if sector.checked_add(count).is_none_or(|end| end > capacity) {
        return Err(DeviceError::Bounds);
    }
    Ok(())
}
pub trait BlockDevice {
    fn sector_count(&self) -> u64;
    fn read_sector(
        &mut self,
        sector: u64,
        output: &mut [u8; SECTOR_SIZE],
    ) -> Result<(), DeviceError>;
    fn write_sector(&mut self, sector: u64, input: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError>;
    /// Contiguous sectors. Drivers may batch within their own bounded DMA area.
    /// On failure the operation may be partial; callers must not commit it.
    fn read_sectors(&mut self, sector: u64, output: &mut [u8]) -> Result<(), DeviceError> {
        validate_block_range(sector, output.len(), self.sector_count())?;
        for (i, block) in output.chunks_exact_mut(SECTOR_SIZE).enumerate() {
            self.read_sector(sector + i as u64, block.try_into().expect("sector size"))?;
        }
        Ok(())
    }
    fn write_sectors(&mut self, sector: u64, input: &[u8]) -> Result<(), DeviceError> {
        validate_block_range(sector, input.len(), self.sector_count())?;
        for (i, block) in input.chunks_exact(SECTOR_SIZE).enumerate() {
            self.write_sector(sector + i as u64, block.try_into().expect("sector size"))?;
        }
        Ok(())
    }
    /// A successful return establishes durability before a commit marker is written.
    fn flush(&mut self) -> Result<(), DeviceError>;
}
pub trait EntropySource {
    fn fill(&mut self, output: &mut [u8]) -> Result<(), DeviceError>;
}
pub trait NetworkDevice {
    /// Optional, bounded IRQ admission on the BSP's already-owned device. The
    /// handler only acknowledges and wakes its supervisor; it never drains RX.
    fn enable_interrupts<C: crate::InterruptController>(&mut self) -> Result<(), DeviceError> {
        Err(DeviceError::Unavailable)
    }
    fn interrupt(_irq: u32) -> bool {
        false
    }
    /// Public development metadata only; None means the driver has no admitted
    /// IRQ counter. No address, packet bytes or private receive state is exposed.
    fn interrupt_count() -> Option<u64> {
        None
    }
    fn address(&self) -> [u8; 6];
    fn can_transmit(&mut self) -> Result<bool, DeviceError> {
        Ok(true)
    }
    fn receive(&mut self, packet: &mut [u8]) -> Result<Option<usize>, DeviceError>;
    fn transmit(&mut self, packet: &[u8]) -> Result<(), DeviceError>;
}

/// Explicitly absent hardware. No backing buffer, emulation or successful I/O.
pub struct Unavailable;
impl BlockDevice for Unavailable {
    fn sector_count(&self) -> u64 {
        0
    }
    fn read_sector(&mut self, _: u64, _: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        Err(DeviceError::Unavailable)
    }
    fn write_sector(&mut self, _: u64, _: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        Err(DeviceError::Unavailable)
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        Err(DeviceError::Unavailable)
    }
}
impl EntropySource for Unavailable {
    fn fill(&mut self, _: &mut [u8]) -> Result<(), DeviceError> {
        Err(DeviceError::Unavailable)
    }
}
impl NetworkDevice for Unavailable {
    fn address(&self) -> [u8; 6] {
        [0; 6]
    }
    fn can_transmit(&mut self) -> Result<bool, DeviceError> {
        Err(DeviceError::Unavailable)
    }
    fn receive(&mut self, _: &mut [u8]) -> Result<Option<usize>, DeviceError> {
        Err(DeviceError::Unavailable)
    }
    fn transmit(&mut self, _: &[u8]) -> Result<(), DeviceError> {
        Err(DeviceError::Unavailable)
    }
}
impl crate::InputDevice for Unavailable {
    unsafe fn init() -> Result<Self, &'static str> {
        Err("physical input not ported")
    }
    fn poll(&mut self) -> Option<crate::InputEvent> {
        None
    }
}
