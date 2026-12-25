use gen_app_contract::{AppError, connectivity::DefaultService};
use gen_apps::ApplicationManager;
use gen_hal::{
    connectivity::BluetoothBond,
    services::{BlockDevice, DeviceError, SECTOR_SIZE},
};
use gen_runtime::{
    Runtime,
    radio_preferences::{MAX_BONDS, RadioPreferences},
};
#[derive(Clone)]
struct Disk(Vec<[u8; SECTOR_SIZE]>);
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_sector(&mut self, n: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *out = *self.0.get(n as usize).ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, n: u64, bytes: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *self.0.get_mut(n as usize).ok_or(DeviceError::Bounds)? = *bytes;
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }
}
#[test]
fn stable_defaults_and_bonds_roundtrip_with_strict_bounded_decoding() {
    let mut prefs = RadioPreferences::default();
    prefs
        .set_default(DefaultService::Voice, Some([3; 32]))
        .unwrap();
    prefs
        .set_default(DefaultService::Sms, Some([4; 32]))
        .unwrap();
    for i in 1..=MAX_BONDS {
        prefs
            .save_bond(BluetoothBond::new([i as u8; 32], "headphones", &[9; 128]).unwrap())
            .unwrap();
    }
    assert_eq!(
        prefs.save_bond(BluetoothBond::new([90; 32], "overflow", &[1]).unwrap()),
        Err(AppError::Capacity)
    );
    let encoded = prefs.encode().unwrap();
    let decoded = RadioPreferences::decode(&encoded).unwrap();
    assert_eq!(decoded.default_sim(DefaultService::Voice), Some(&[3; 32]));
    assert_eq!(decoded.default_sim(DefaultService::Sms), Some(&[4; 32]));
    assert_eq!(decoded.bonds().count(), MAX_BONDS);
    for len in 0..encoded.len() {
        assert!(RadioPreferences::decode(&encoded[..len]).is_err());
    }
    let mut trailing = encoded.to_vec();
    trailing.push(0);
    assert!(RadioPreferences::decode(&trailing).is_err());
    prefs.forget_bond(&[1; 32]).unwrap();
    assert_eq!(prefs.bonds().count(), MAX_BONDS - 1);
    assert_eq!(
        prefs.set_default(DefaultService::Voice, Some([0; 32])),
        Err(AppError::Invalid)
    );
}
#[test]
fn encrypted_preferences_survive_remount_but_are_inaccessible_while_locked() {
    let mut runtime = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 4096])).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .provision(&mut manager, &mut b"test radio password".to_vec(), 0)
        .unwrap();
    runtime
        .save_radio_default(DefaultService::Voice, Some([7; 32]))
        .unwrap();
    runtime
        .save_bluetooth_bond(
            BluetoothBond::new([8; 32], "private-device-name", b"private-link-key").unwrap(),
        )
        .unwrap();
    let disk = runtime.into_device();
    assert!(
        !disk
            .0
            .as_flattened()
            .windows(19)
            .any(|w| w == b"private-device-name")
    );
    assert!(
        !disk
            .0
            .as_flattened()
            .windows(16)
            .any(|w| w == b"private-link-key")
    );
    let mut runtime = Runtime::mount(disk).unwrap();
    assert!(matches!(
        runtime.load_radio_preferences(),
        Err(AppError::Locked)
    ));
    runtime
        .unlock(&mut manager, &mut b"test radio password".to_vec(), 1)
        .unwrap();
    let prefs = runtime.load_radio_preferences().unwrap();
    assert_eq!(prefs.default_sim(DefaultService::Voice), Some(&[7; 32]));
    assert_eq!(
        prefs.bonds().next().unwrap().material(),
        b"private-link-key"
    );
    runtime.forget_bluetooth_bond(&[8; 32]).unwrap();
    assert_eq!(runtime.load_radio_preferences().unwrap().bonds().count(), 0);
}
