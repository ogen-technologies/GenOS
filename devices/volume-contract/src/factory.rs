//! Offline logical-format constructor. It formats a virtual BLANK volume with
//! the real ObjectStore, then emits only the ownership anchor/control prefix.
//! It never reads, erases, formats or opens a physical device.
use crate::{ANCHOR_BYTES, ANCHOR_SECTORS, Descriptor, SECTOR_BYTES};
use alloc::vec;
use alloc::vec::Vec;
use gen_hal::services::{BlockDevice, DeviceError, validate_block_range};
pub const CONTROL_BYTES: usize = 2 * 65536;
pub const PREFIX_BYTES: usize = ANCHOR_BYTES + CONTROL_BYTES;
struct BlankVolume {
    sectors: u64,
    controls: Vec<u8>,
}
impl BlockDevice for BlankVolume {
    fn sector_count(&self) -> u64 {
        self.sectors
    }
    fn read_sector(
        &mut self,
        sector: u64,
        out: &mut [u8; SECTOR_BYTES],
    ) -> Result<(), DeviceError> {
        self.read_sectors(sector, out)
    }
    fn read_sectors(&mut self, sector: u64, out: &mut [u8]) -> Result<(), DeviceError> {
        validate_block_range(sector, out.len(), self.sectors)?;
        out.fill(0);
        if sector < (CONTROL_BYTES / SECTOR_BYTES) as u64 {
            let at = sector as usize * SECTOR_BYTES;
            let n = out.len().min(CONTROL_BYTES - at);
            out[..n].copy_from_slice(&self.controls[at..at + n]);
        }
        Ok(())
    }
    fn write_sector(&mut self, sector: u64, bytes: &[u8; SECTOR_BYTES]) -> Result<(), DeviceError> {
        if sector >= (CONTROL_BYTES / SECTOR_BYTES) as u64 {
            return Err(DeviceError::Bounds);
        }
        let at = sector as usize * SECTOR_BYTES;
        self.controls[at..at + SECTOR_BYTES].copy_from_slice(bytes);
        Ok(())
    }
    // In-memory staging only. The host writer must fsync the emitted artifact;
    // physical durability belongs to the deployment adapter and native driver.
    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }
}
pub fn prefix(descriptor: &Descriptor) -> Result<Vec<u8>, gen_storage::StoreError> {
    let device = BlankVolume {
        sectors: descriptor.data().sectors,
        controls: vec![0; CONTROL_BYTES],
    };
    let store = gen_storage::ObjectStore::format(device)?;
    let mut out = Vec::with_capacity(PREFIX_BYTES);
    for sector in 0..ANCHOR_SECTORS {
        out.extend_from_slice(
            &descriptor
                .anchor_sector(sector)
                .expect("fixed anchor range"),
        );
    }
    out.extend_from_slice(&store.into_device().controls);
    Ok(out)
}
/// Validate an empty factory prefix using the actual store decoder, without
/// scanning unallocated virtual sectors or accepting a foreign directory.
pub fn verify_prefix(bytes: &[u8]) -> Result<Descriptor, gen_storage::StoreError> {
    use gen_storage::StoreError;
    if bytes.len() != PREFIX_BYTES {
        return Err(StoreError::Corrupt);
    }
    let descriptor =
        Descriptor::parse(&bytes[..crate::DESCRIPTOR_BYTES]).map_err(|_| StoreError::Corrupt)?;
    for index in 0..ANCHOR_SECTORS {
        let at = index as usize * SECTOR_BYTES;
        descriptor
            .verify_anchor_sector(index, bytes[at..at + SECTOR_BYTES].try_into().unwrap())
            .map_err(|_| StoreError::Corrupt)?;
    }
    let device = BlankVolume {
        sectors: descriptor.data().sectors,
        controls: bytes[ANCHOR_BYTES..].to_vec(),
    };
    let store = gen_storage::ObjectStore::mount(device)?;
    if store.keys().next().is_some() {
        return Err(StoreError::Corrupt);
    }
    Ok(descriptor)
}
