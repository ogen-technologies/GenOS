#![cfg(feature = "factory")]
use gen_hal::services::{BlockDevice, DeviceError};
use gen_storage::{ObjectStore, VolumeState};
use ogen_device_volume::{ANCHOR_BYTES, Descriptor, Partition};
struct Readback(Vec<u8>);
impl BlockDevice for Readback {
    fn sector_count(&self) -> u64 {
        2048
    }
    fn read_sector(&mut self, s: u64, o: &mut [u8; 512]) -> Result<(), DeviceError> {
        if s >= 2048 {
            return Err(DeviceError::Bounds);
        }
        o.fill(0);
        let at = s as usize * 512;
        if at < self.0.len() {
            o.copy_from_slice(&self.0[at..at + 512]);
        }
        Ok(())
    }
    fn write_sector(&mut self, _s: u64, _i: &[u8; 512]) -> Result<(), DeviceError> {
        Err(DeviceError::ReadOnly)
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        Err(DeviceError::ReadOnly)
    }
}
#[test]
fn staged_prefix_mounts_as_a_real_empty_store_without_a_whole_disk_image() {
    let d = Descriptor::new(
        100_000,
        Partition {
            index: 7,
            first: 8192,
            sectors: 2056,
            guid: [4; 16],
        },
        [5; 16],
    )
    .unwrap();
    let bytes = ogen_device_volume::factory::prefix(&d).unwrap();
    assert_eq!(
        ogen_device_volume::factory::verify_prefix(&bytes).unwrap(),
        d
    );
    assert_eq!(bytes.len(), 135168);
    for (i, sector) in bytes[..ANCHOR_BYTES].chunks_exact(512).enumerate() {
        d.verify_anchor_sector(i as u64, sector.try_into().unwrap())
            .unwrap();
    }
    let controls = bytes[ANCHOR_BYTES..].to_vec();
    let mut disk = Readback(controls.clone());
    assert_eq!(ObjectStore::probe(&mut disk), Ok(VolumeState::Installed));
    assert_eq!(
        ObjectStore::mount(Readback(controls))
            .unwrap()
            .keys()
            .count(),
        0
    );
    // Corruption of the only initialized bank must not become a fresh format.
    let mut controls = bytes[ANCHOR_BYTES..].to_vec();
    let bank = if controls[..8].iter().any(|b| *b != 0) {
        0
    } else {
        65536
    };
    controls[bank + 64] ^= 1;
    assert!(ObjectStore::mount(Readback(controls)).is_err());
    let mut corrupted = bytes.clone();
    corrupted[ANCHOR_BYTES + bank + 64] ^= 1;
    assert!(ogen_device_volume::factory::verify_prefix(&corrupted).is_err());
    corrupted = bytes;
    corrupted[1024] = 1;
    assert!(ogen_device_volume::factory::verify_prefix(&corrupted).is_err());
}
