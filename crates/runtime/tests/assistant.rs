use gen_app_contract::{AppError, Resource};
use gen_apps::ApplicationManager;
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::Runtime;
use gen_system::assistant::Preferences;
use std::{cell::Cell, rc::Rc};

#[derive(Clone)]
struct Disk {
    blocks: Vec<[u8; SECTOR_SIZE]>,
    fail_flush: Rc<Cell<bool>>,
}
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.blocks.len() as u64
    }
    fn read_sector(&mut self, sector: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *out = *self
            .blocks
            .get(sector as usize)
            .ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, sector: u64, data: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *self
            .blocks
            .get_mut(sector as usize)
            .ok_or(DeviceError::Bounds)? = *data;
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        if self.fail_flush.get() {
            Err(DeviceError::Failed)
        } else {
            Ok(())
        }
    }
}
fn provision() -> (Box<Runtime<Disk>>, Box<ApplicationManager>) {
    let (runtime, manager, _) = provision_fallible();
    (runtime, manager)
}
fn provision_fallible() -> (Box<Runtime<Disk>>, Box<ApplicationManager>, Rc<Cell<bool>>) {
    let fail_flush = Rc::new(Cell::new(false));
    let mut runtime = Box::new(
        Runtime::format(Disk {
            blocks: vec![[0; SECTOR_SIZE]; 8192],
            fail_flush: fail_flush.clone(),
        })
        .unwrap(),
    );
    assert_eq!(runtime.assistant_preferences(), Err(AppError::Locked));
    let mut manager = Box::new(ApplicationManager::new());
    runtime
        .provision(&mut manager, &mut b"disposable assistant test".to_vec(), 0)
        .unwrap();
    (runtime, manager, fail_flush)
}
#[test]
fn preferences_are_authenticated_encrypted_persistent_and_never_microphone_authority() {
    let (mut runtime, mut manager) = provision();
    assert_eq!(runtime.assistant_preferences(), Ok(Preferences::default()));
    let preferences = Preferences {
        enabled: true,
        voice: true,
    };
    runtime.save_assistant_preferences(preferences).unwrap();
    assert_eq!(runtime.assistant_preferences(), Ok(preferences));
    for record in manager.records() {
        if let Some(subject) = record.subject {
            assert!(
                manager
                    .policy()
                    .blocked_reason(subject, Resource::Microphone, 0)
                    .is_some()
            );
        }
    }
    runtime.lock(&mut manager, 1).unwrap();
    assert_eq!(runtime.assistant_preferences(), Err(AppError::Locked));
    let disk = runtime.into_device();
    let bytes: Vec<u8> = disk.blocks.iter().flat_map(|b| b.iter().copied()).collect();
    assert!(!bytes.windows(16).any(|bytes| bytes == preferences.encode()));
    let mut runtime = Box::new(Runtime::mount(disk).unwrap());
    let mut manager = Box::new(ApplicationManager::new());
    runtime
        .unlock(&mut manager, &mut b"disposable assistant test".to_vec(), 2)
        .unwrap();
    assert_eq!(runtime.assistant_preferences(), Ok(preferences));
    runtime
        .save_assistant_preferences(Preferences::default())
        .unwrap();
    runtime.lock(&mut manager, 3).unwrap();
    let mut runtime = Box::new(Runtime::mount(runtime.into_device()).unwrap());
    let mut manager = Box::new(ApplicationManager::new());
    runtime
        .unlock(&mut manager, &mut b"disposable assistant test".to_vec(), 4)
        .unwrap();
    assert_eq!(runtime.assistant_preferences(), Ok(Preferences::default()));
}

#[test]
fn a_failed_durable_consent_write_never_reports_success() {
    let (mut runtime, _, fail_flush) = provision_fallible();
    fail_flush.set(true);
    assert_eq!(
        runtime.save_assistant_preferences(Preferences {
            enabled: true,
            voice: true,
        }),
        Err(AppError::Storage)
    );
}

#[test]
fn temporary_sessions_do_not_inherit_or_overwrite_private_consent() {
    let (mut runtime, mut manager) = provision();
    let preferences = Preferences {
        enabled: true,
        voice: true,
    };
    runtime.save_assistant_preferences(preferences).unwrap();
    runtime.begin_temporary_session(&mut manager, 1).unwrap();
    assert!(!runtime.assistant_preferences_persistent());
    assert_eq!(runtime.assistant_preferences(), Err(AppError::Denied));
    assert_eq!(
        runtime.save_assistant_preferences(Preferences::default()),
        Err(AppError::Denied)
    );
    runtime.end_guest_session();
    assert_eq!(runtime.assistant_preferences(), Err(AppError::Locked));
    runtime
        .unlock(&mut manager, &mut b"disposable assistant test".to_vec(), 2)
        .unwrap();
    assert_eq!(runtime.assistant_preferences(), Ok(preferences));
}

#[test]
fn modified_private_preferences_are_rejected_without_a_permissive_fallback() {
    let (mut runtime, mut manager) = provision();
    runtime
        .save_assistant_preferences(Preferences {
            enabled: true,
            voice: true,
        })
        .unwrap();
    runtime.lock(&mut manager, 1).unwrap();
    let mut store = gen_storage::ObjectStore::mount(runtime.into_device()).unwrap();
    let id = gen_storage::ObjectId(gen_crypto::digest(b"ogen.system.assistant-preferences.v1"));
    let mut record = store.read(id).unwrap();
    record.bytes[0] ^= 1;
    let mut transaction = store.begin(512).unwrap();
    transaction.put(id, &record.bytes).unwrap();
    transaction.commit().unwrap();
    let mut runtime = Box::new(Runtime::mount(store.into_device()).unwrap());
    let mut manager = Box::new(ApplicationManager::new());
    runtime
        .unlock(&mut manager, &mut b"disposable assistant test".to_vec(), 2)
        .unwrap();
    assert!(runtime.assistant_preferences().is_err());
}
