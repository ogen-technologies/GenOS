use gen_hal::services::{BlockDevice, DeviceError};
use gen_storage::{ObjectId, ObjectStore};
#[derive(Clone)]
struct Disk(Vec<[u8; 512]>);
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_sector(&mut self, s: u64, o: &mut [u8; 512]) -> Result<(), DeviceError> {
        *o = *self.0.get(s as usize).ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, s: u64, i: &[u8; 512]) -> Result<(), DeviceError> {
        *self.0.get_mut(s as usize).ok_or(DeviceError::Bounds)? = *i;
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }
}
fn blank() -> Disk {
    ObjectStore::format(Disk(vec![[0; 512]; 2048]))
        .unwrap()
        .into_device()
}
#[test]
fn v7_commits_two_generations_and_authenticates_after_device_remount() {
    let nonce = [0x74; 16];
    let disk = ogen_lab_volume::exercise(blank(), &nonce).unwrap();
    ogen_lab_volume::verify(disk.clone(), &nonce).unwrap();
    assert_eq!(
        ogen_lab_volume::verify(disk.clone(), &[0x75; 16]),
        Err(ogen_lab_volume::Error::Contents)
    );
    let raw = disk.0.iter().flatten().copied().collect::<Vec<_>>();
    assert!(
        !raw.windows(48)
            .any(|b| b == b"OGEN native encrypted persistence qualification v1")
    );
    assert!(!raw.windows(16).any(|b| b == nonce));
}
#[test]
fn foreign_or_already_exercised_store_is_never_reprovisioned() {
    let mut store = ObjectStore::mount(blank()).unwrap();
    let mut tx = store.begin(512).unwrap();
    tx.put(ObjectId([3; 32]), b"foreign").unwrap();
    tx.commit().unwrap();
    assert!(matches!(
        ogen_lab_volume::exercise(store.into_device(), &[7; 16]),
        Err(ogen_lab_volume::Error::Foreign)
    ));
    let disk = ogen_lab_volume::exercise(blank(), &[7; 16]).unwrap();
    assert!(matches!(
        ogen_lab_volume::exercise(disk, &[7; 16]),
        Err(ogen_lab_volume::Error::Foreign)
    ));
}
