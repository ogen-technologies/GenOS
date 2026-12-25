use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE, validate_block_range};

struct Disk {
    blocks: [[u8; SECTOR_SIZE]; 8],
    calls: Vec<u64>,
    fail: Option<u64>,
}
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        8
    }
    fn read_sector(&mut self, sector: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        self.calls.push(sector);
        *out = self.blocks[sector as usize];
        Ok(())
    }
    fn write_sector(&mut self, sector: u64, bytes: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        self.calls.push(sector);
        if self.fail == Some(sector) {
            return Err(DeviceError::Failed);
        }
        self.blocks[sector as usize] = *bytes;
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }
}
fn disk() -> Disk {
    Disk {
        blocks: [[0; SECTOR_SIZE]; 8],
        calls: Vec::new(),
        fail: None,
    }
}

#[test]
fn portable_bulk_adapter_preserves_sector_order_and_exact_bytes() {
    let mut disk = disk();
    let bytes: Vec<_> = (0..SECTOR_SIZE * 3)
        .map(|i| (i / SECTOR_SIZE + 1) as u8)
        .collect();
    disk.write_sectors(5, &bytes).unwrap();
    assert_eq!(disk.calls, [5, 6, 7]);
    let mut read = vec![0; bytes.len()];
    disk.read_sectors(5, &mut read).unwrap();
    assert_eq!(read, bytes);
    assert_eq!(disk.blocks[4], [0; SECTOR_SIZE]);
}
#[test]
fn invalid_bulk_ranges_fail_before_any_partial_io() {
    let mut disk = disk();
    for (sector, length) in [(0, 513), (7, 1024), (9, 0), (u64::MAX, 512)] {
        assert_eq!(
            disk.write_sectors(sector, &vec![1; length]),
            Err(DeviceError::Bounds)
        );
        assert_eq!(
            disk.read_sectors(sector, &mut vec![0; length]),
            Err(DeviceError::Bounds)
        );
    }
    disk.write_sectors(8, &[]).unwrap();
    disk.read_sectors(8, &mut []).unwrap();
    assert!(disk.calls.is_empty());
    assert_eq!(
        validate_block_range(u64::MAX, 512, u64::MAX),
        Err(DeviceError::Bounds)
    );
}
#[test]
fn fallback_stops_after_a_partial_failure_without_issuing_later_sectors() {
    let mut disk = disk();
    disk.fail = Some(4);
    assert_eq!(
        disk.write_sectors(2, &[7; SECTOR_SIZE * 4]),
        Err(DeviceError::Failed)
    );
    assert_eq!(disk.calls, [2, 3, 4]);
    assert_eq!(disk.blocks[3], [7; SECTOR_SIZE]);
    assert_eq!(disk.blocks[4], [0; SECTOR_SIZE]);
    assert_eq!(disk.blocks[5], [0; SECTOR_SIZE]);
}
