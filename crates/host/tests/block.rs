use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_host::FileDisk;

#[test]
fn contiguous_file_io_is_bounded_and_survives_reopen() {
    let path = std::env::temp_dir().join(format!(
        "ogen-block-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut disk = FileDisk::create(&path, (SECTOR_SIZE * 8) as u64).unwrap();
    assert!(
        FileDisk::open(&path).is_err(),
        "a second description cannot mutate a live image"
    );
    let bytes: Vec<_> = (0..SECTOR_SIZE * 6).map(|i| (i % 251) as u8).collect();
    disk.write_sectors(1, &bytes).unwrap();
    disk.flush().unwrap();
    assert_eq!(
        disk.write_sectors(7, &[1; SECTOR_SIZE * 2]),
        Err(DeviceError::Bounds)
    );
    assert_eq!(disk.read_sectors(0, &mut [0; 3]), Err(DeviceError::Bounds));
    disk.write_sectors(8, &[]).unwrap();
    drop(disk);
    let mut disk = FileDisk::open(&path).unwrap();
    let mut read = vec![0; bytes.len()];
    disk.read_sectors(1, &mut read).unwrap();
    assert_eq!(read, bytes);
    assert_eq!(
        std::fs::metadata(&path).unwrap().len(),
        (8 * SECTOR_SIZE) as u64
    );
    drop(disk);
    std::fs::remove_file(path).unwrap();
}
