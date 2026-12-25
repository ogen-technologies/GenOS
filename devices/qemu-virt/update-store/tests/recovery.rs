use gen_hal::{
    services::{BlockDevice, DeviceError, SECTOR_SIZE},
    update::{Slot, Trial, UpdateStorage},
};
use ogen_qemu_update::{DATA_OFFSET, DISK_BYTES, Store};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
#[derive(Default)]
struct Memory {
    sectors: BTreeMap<u64, [u8; SECTOR_SIZE]>,
    cut: Option<usize>,
    operations: usize,
}
#[derive(Clone, Default)]
struct Disk(Rc<RefCell<Memory>>);
impl Disk {
    fn power_cut_at(&self, n: usize) {
        let mut d = self.0.borrow_mut();
        d.cut = Some(n);
        d.operations = 0;
    }
    fn reboot(&self) {
        self.0.borrow_mut().cut = None;
    }
}
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        DISK_BYTES / 512
    }
    fn read_sector(&mut self, n: u64, b: &mut [u8; 512]) -> Result<(), DeviceError> {
        *b = self.0.borrow().sectors.get(&n).copied().unwrap_or([0; 512]);
        Ok(())
    }
    fn write_sector(&mut self, n: u64, b: &[u8; 512]) -> Result<(), DeviceError> {
        let mut d = self.0.borrow_mut();
        d.operations += 1;
        if d.cut.is_some_and(|c| d.operations >= c) {
            if d.cut == Some(d.operations) {
                d.sectors.entry(n).or_insert([0; 512])[..137].copy_from_slice(&b[..137]);
            }
            return Err(DeviceError::Failed);
        }
        d.sectors.insert(n, *b);
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        let mut d = self.0.borrow_mut();
        d.operations += 1;
        if d.cut.is_some_and(|c| d.operations >= c) {
            Err(DeviceError::Failed)
        } else {
            Ok(())
        }
    }
}
fn trial(slot: Slot, sequence: u64) -> Trial {
    Trial {
        slot,
        bytes: 1000,
        sha256: [sequence as u8; 32],
        sequence,
    }
}
fn setup() -> (Disk, Store<Disk>) {
    let disk = Disk::default();
    let store = Store::initialize(disk.clone(), trial(Slot::A, 1)).unwrap();
    (disk, store)
}
#[test]
fn one_shot_health_and_failure_cannot_rearm_or_ack_stale_trial() {
    let (disk, mut store) = setup();
    let candidate = trial(Slot::B, 2);
    assert!(store.confirm_trial(candidate).is_err());
    store.arm_trial(candidate).unwrap();
    store.arm_trial(candidate).unwrap();
    assert_eq!(store.select_boot().unwrap(), candidate);
    assert!(store.arm_trial(candidate).is_err());
    drop(store);
    let mut store = Store::open(disk).unwrap();
    assert_eq!(store.select_boot().unwrap(), trial(Slot::A, 1));
    assert!(store.confirm_trial(candidate).is_err());
    assert!(store.arm_trial(candidate).is_err());
    let newer = trial(Slot::B, 3);
    store.arm_trial(newer).unwrap();
    assert_eq!(store.select_boot().unwrap(), newer);
    store.confirm_trial(newer).unwrap();
    assert_eq!(store.select_boot().unwrap(), newer);
    assert!(store.write_inactive(Slot::B, 0, b"no").is_err());
}
#[test]
fn every_torn_record_write_preserves_confirmed_slot_and_provisioning() {
    for cut in 1..=10 {
        let (disk, mut store) = setup();
        disk.0
            .borrow_mut()
            .sectors
            .insert(DATA_OFFSET / 512, [0x95; 512]);
        disk.power_cut_at(cut);
        let _ = store.arm_trial(trial(Slot::B, 2));
        drop(store);
        disk.reboot();
        let mut store = Store::open(disk.clone()).unwrap();
        assert_eq!(store.confirmed(), trial(Slot::A, 1));
        let selected = store.select_boot().unwrap();
        assert!(selected == trial(Slot::A, 1) || selected == trial(Slot::B, 2));
        if selected.slot == Slot::B {
            drop(store);
            let mut store = Store::open(disk.clone()).unwrap();
            assert_eq!(store.select_boot().unwrap().slot, Slot::A);
        }
        assert_eq!(disk.0.borrow().sectors[&(DATA_OFFSET / 512)], [0x95; 512]);
    }
}
#[test]
fn interrupted_confirmation_never_confirms_unexecuted_or_different_image() {
    for cut in 1..=10 {
        let (disk, mut store) = setup();
        let trial = trial(Slot::B, 2);
        store.arm_trial(trial).unwrap();
        store.select_boot().unwrap();
        disk.power_cut_at(cut);
        let _ = store.confirm_trial(trial);
        drop(store);
        disk.reboot();
        let mut store = Store::open(disk).unwrap();
        let selected = store.select_boot().unwrap();
        assert_eq!(selected, store.confirmed());
        assert!(selected.sequence == 1 || selected == trial);
    }
}
