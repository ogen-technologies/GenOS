#[path = "../../package/tests/support/mod.rs"]
mod elf;
use gen_app_contract::*;
use gen_apps::ApplicationManager;
use gen_crypto::{Usage, Vault};
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::*;
#[derive(Clone)]
struct Disk(Vec<[u8; SECTOR_SIZE]>);
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_sector(&mut self, index: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *out = *self.0.get(index as usize).ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, index: u64, data: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *self.0.get_mut(index as usize).ok_or(DeviceError::Bounds)? = *data;
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }
}
fn manifest(version: u64) -> AppManifest {
    AppManifest {
        target: None,
        bundle: Text::literal("org.example.counter"),
        name: Text::literal("Compteur"),
        description: Text::EMPTY,
        version,
        abi: 4,
        permissions: Permissions::NONE
            .with(Resource::Microphone)
            .with(Resource::DataShare),
        data_schema: 1,
        icon_color: 0x85cbb5,
        integration: None,
        fields: [
            Some(FieldDeclaration {
                key: Text::literal("count"),
                label: Text::literal("Compteur"),
                kind: ValueKind::Integer,
                ttl_seconds: 300,
            }),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        ],
    }
}

#[test]
fn resident_receipts_skip_payload_reads_but_never_cache_authorization() {
    use std::{cell::Cell, rc::Rc};
    struct Counted {
        disk: Disk,
        reads: Rc<Cell<usize>>,
    }
    impl BlockDevice for Counted {
        fn sector_count(&self) -> u64 {
            self.disk.sector_count()
        }
        fn read_sector(&mut self, n: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
            self.reads.set(self.reads.get() + 1);
            self.disk.read_sector(n, out)
        }
        fn write_sector(&mut self, n: u64, data: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
            self.disk.write_sector(n, data)
        }
        fn flush(&mut self) -> Result<(), DeviceError> {
            self.disk.flush()
        }
    }
    let reads = Rc::new(Cell::new(0));
    let mut runtime = Runtime::format(Counted {
        disk: Disk(vec![[0; SECTOR_SIZE]; 8192]),
        reads: reads.clone(),
    })
    .unwrap();
    let mut manager = ApplicationManager::new();
    let password = b"phrase pour cache applicatif";
    runtime
        .provision(&mut manager, &mut password.to_vec(), 0)
        .unwrap();
    runtime
        .bind_account(
            &mut manager,
            gen_system::account::VerifiedAccount {
                id: gen_system::account::AccountId([42; 32]),
            },
            0,
        )
        .unwrap();
    let mut signer = Vault::default();
    let signer_key = signer.generate(Usage::MlDsa65Private).unwrap();
    let bytes = gen_package::sign(&manifest(1), &elf::valid(), &signer, signer_key).unwrap();
    let review = runtime.review(&manager, &bytes).unwrap();
    runtime
        .approve_publisher(
            &manager,
            Publisher {
                fingerprint: review.publisher,
                label: Text::literal("Test"),
            },
        )
        .unwrap();
    let review = runtime.review(&manager, &bytes).unwrap();
    let id = runtime.install(&mut manager, &bytes, &review, 0).unwrap();
    let instance = manager.launch(id, 0).unwrap();
    let before = reads.get();
    let (receipt, loaded) = runtime.load_for_execution(&manager, instance).unwrap();
    assert_eq!(loaded, elf::valid());
    assert!(reads.get() > before);
    let before = reads.get();
    for _ in 0..128 {
        assert_eq!(
            runtime.resident_is_current(&manager, instance, &receipt),
            Ok(true)
        );
    }
    assert_eq!(
        reads.get(),
        before,
        "resident authorization read a package sector"
    );
    runtime
        .write_private(&manager, instance, 0, b"persist across code eviction")
        .unwrap();
    assert_eq!(
        runtime.resident_is_current(&manager, instance, &receipt),
        Ok(true)
    );
    runtime.set_operation_probe(|| false);
    assert_eq!(
        runtime.resident_is_current(&manager, instance, &receipt),
        Err(AppError::StaleInstance)
    );
    assert!(runtime.load_for_execution(&manager, instance).is_err());
    // Revoke after reading/verifying has started: no receipt may be issued.
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CHECKS: AtomicUsize = AtomicUsize::new(0);
    CHECKS.store(0, Ordering::Relaxed);
    runtime.set_operation_probe(|| CHECKS.fetch_add(1, Ordering::Relaxed) < 2);
    let before = reads.get();
    assert!(matches!(
        runtime.load_for_execution(&manager, instance),
        Err(AppError::StaleInstance)
    ));
    assert!(reads.get() > before);
    runtime.set_operation_probe(|| true);
    manager.close(id, 1).unwrap();
    assert_eq!(
        runtime.resident_is_current(&manager, instance, &receipt),
        Err(AppError::StaleInstance)
    );
    let restarted = manager.launch(id, 1).unwrap();
    assert_eq!(
        runtime.resident_is_current(&manager, restarted, &receipt),
        Ok(false)
    );
    let (restart_receipt, _) = runtime.load_for_execution(&manager, restarted).unwrap();
    runtime.lock(&mut manager, 2).unwrap();
    assert_eq!(
        runtime.resident_is_current(&manager, restarted, &restart_receipt),
        Err(AppError::Locked)
    );
    // A fresh mount may repeat instance generations, but never its receipt session.
    let device = runtime.into_device();
    let mut runtime = Runtime::mount(device).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .unlock(&mut manager, &mut password.to_vec(), 0)
        .unwrap();
    let restored = manager.launch(id, 0).unwrap();
    assert_eq!(restored.generation, instance.generation);
    assert_eq!(
        runtime.resident_is_current(&manager, restored, &receipt),
        Ok(false)
    );
    let (current, _) = runtime.load_for_execution(&manager, restored).unwrap();
    // An update changes the generation even if trusted metadata accidentally
    // reuses an artifact digest; it cannot inherit the old validation receipt.
    let record = manager.get(id).unwrap().clone();
    manager
        .activate_verified(id, record.publisher, manifest(2), record.artifact, 1)
        .unwrap();
    let updated = manager.launch(id, 1).unwrap();
    assert_eq!(
        runtime.resident_is_current(&manager, updated, &current),
        Ok(false)
    );
    assert!(matches!(
        runtime.load_for_execution(&manager, updated),
        Err(AppError::Authentication)
    ));
    runtime
        .revoke_publisher(&mut manager, review.publisher, 2)
        .unwrap();
    assert!(
        runtime
            .resident_is_current(&manager, updated, &current)
            .is_err()
    );
}
#[test]
fn cancelled_operations_cannot_restore_a_vault_or_read_private_preferences() {
    let mut manager = ApplicationManager::new();
    let mut runtime = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    runtime
        .provision(
            &mut manager,
            &mut b"phrase secrete pour annulation".to_vec(),
            0,
        )
        .unwrap();
    runtime
        .bind_account(
            &mut manager,
            gen_system::account::VerifiedAccount {
                id: gen_system::account::AccountId([42; 32]),
            },
            0,
        )
        .unwrap();
    runtime.write_preferences(b"private preferences").unwrap();
    runtime.set_operation_probe(|| false);
    assert_eq!(runtime.read_preferences(), Err(AppError::StaleInstance));
    // Cancellation must never prevent teardown, even if its return is stale.
    let _ = runtime.lock(&mut manager, 1);
    assert!(!runtime.unlocked());
    assert!(manager.policy().locked());
    let mut password = b"phrase secrete pour annulation".to_vec();
    assert_eq!(
        runtime.unlock(&mut manager, &mut password, 2),
        Err(AppError::StaleInstance)
    );
    assert!(password.iter().all(|b| *b == 0));
    assert!(!runtime.unlocked());
}
#[test]
fn install_private_storage_reboot_update_revocation_and_uninstall() {
    let mut manager = ApplicationManager::new();
    let mut runtime = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    let recovery = runtime
        .provision(
            &mut manager,
            &mut b"une phrase secrete pour le test".to_vec(),
            0,
        )
        .unwrap();
    runtime
        .bind_account(
            &mut manager,
            gen_system::account::VerifiedAccount {
                id: gen_system::account::AccountId([42; 32]),
            },
            0,
        )
        .unwrap();
    let mut signer = Vault::default();
    let handle = signer.generate(Usage::MlDsa65Private).unwrap();
    let bytes = gen_package::sign(&manifest(1), &elf::valid(), &signer, handle).unwrap();
    let review = runtime.review(&manager, &bytes).unwrap();
    assert!(!review.trusted);
    assert_eq!(
        runtime.install(&mut manager, &bytes, &review, 0),
        Err(AppError::UntrustedPublisher)
    );
    runtime
        .approve_publisher(
            &manager,
            Publisher {
                fingerprint: review.publisher,
                label: Text::literal("Éditeur"),
            },
        )
        .unwrap();
    assert_eq!(
        runtime.install(&mut manager, &bytes, &review, 0),
        Err(AppError::StaleInstance)
    );
    let review = runtime.review(&manager, &bytes).unwrap();
    let id = runtime.install(&mut manager, &bytes, &review, 0).unwrap();
    let subject = manager.get(id).unwrap().subject.unwrap();
    assert_eq!(
        manager.policy().rule(subject, Resource::Microphone),
        Rule::DENY
    );
    runtime
        .set_permission(
            &mut manager,
            id,
            Resource::Microphone,
            Rule::new(Mode::Foreground, None),
            0,
        )
        .unwrap();
    runtime
        .set_field_consent(&mut manager, id, 0, true, 0)
        .unwrap();
    runtime
        .write_preferences(b"encrypted desktop preferences")
        .unwrap();
    let instance = manager.launch(id, 0).unwrap();
    runtime
        .write_private(&manager, instance, 0, b"private data never published")
        .unwrap();
    assert_eq!(
        &**runtime.read_private(&manager, instance, 0).unwrap(),
        b"private data never published"
    );
    assert_eq!(runtime.load_executable(&manager, id).unwrap(), elf::valid());
    runtime.lock(&mut manager, 1).unwrap();
    assert!(runtime.read_private(&manager, instance, 0).is_err());
    let disk = runtime.into_device();
    assert!(
        !disk
            .0
            .as_flattened()
            .windows(b"private data never published".len())
            .any(|b| b == b"private data never published")
    );
    let mut runtime = Runtime::mount(disk).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .unlock(
            &mut manager,
            &mut b"une phrase secrete pour le test".to_vec(),
            0,
        )
        .unwrap();
    let subject = manager.get(id).unwrap().subject.unwrap();
    assert_eq!(
        manager.policy().rule(subject, Resource::Microphone).mode,
        Mode::Foreground
    );
    assert_eq!(manager.get(id).unwrap().field_grants, 1);
    assert_eq!(
        &**runtime.read_preferences().unwrap(),
        b"encrypted desktop preferences"
    );
    let instance = manager.launch(id, 0).unwrap();
    assert_eq!(
        &**runtime.read_private(&manager, instance, 0).unwrap(),
        b"private data never published"
    );
    let update = gen_package::sign(&manifest(2), &elf::valid(), &signer, handle).unwrap();
    let review = runtime.review(&manager, &update).unwrap();
    runtime.install(&mut manager, &update, &review, 1).unwrap();
    assert_eq!(manager.get(id).unwrap().field_grants, 1);
    assert!(runtime.read_private(&manager, instance, 0).is_err());
    assert_eq!(runtime.review(&manager, &bytes), Err(AppError::Downgrade));
    let instance = manager.launch(id, 1).unwrap();
    runtime
        .revoke_publisher(&mut manager, review.publisher, 2)
        .unwrap();
    assert!(runtime.load_executable(&manager, id).is_err());
    assert!(runtime.read_private(&manager, instance, 0).is_err());
    runtime.uninstall(&mut manager, id, 2).unwrap();
    assert!(manager.get(id).is_none());
    runtime.lock(&mut manager, 3).unwrap();
    let mut code = recovery.display_code();
    runtime
        .recover(
            &mut manager,
            code.as_mut(),
            &mut b"une nouvelle phrase secrete".to_vec(),
            4,
        )
        .unwrap();
    assert!(manager.get(id).is_none());
}

#[test]
fn emergency_restrictions_survive_unlock_and_storage_remount() {
    let mut manager = ApplicationManager::new();
    let mut runtime = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    runtime
        .provision(&mut manager, &mut b"une phrase pour urgence".to_vec(), 0)
        .unwrap();
    runtime
        .bind_account(
            &mut manager,
            gen_system::account::VerifiedAccount {
                id: gen_system::account::AccountId([42; 32]),
            },
            0,
        )
        .unwrap();
    runtime
        .set_permission(
            &mut manager,
            AppId::Notes,
            Resource::Microphone,
            Rule::new(Mode::Always, None),
            0,
        )
        .unwrap();
    runtime.emergency_stop(&mut manager, 1).unwrap();
    assert!(!runtime.unlocked());
    assert!(manager.policy().locked());
    let mut runtime = Runtime::mount(runtime.into_device()).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .unlock(&mut manager, &mut b"une phrase pour urgence".to_vec(), 0)
        .unwrap();
    for resource in Resource::ALL {
        assert!(manager.policy().killed(resource));
        assert_eq!(manager.policy().rule(Subject::Notes, resource), Rule::DENY);
    }
    runtime.lock(&mut manager, 1).unwrap();
    runtime.emergency_stop(&mut manager, 2).unwrap();
    runtime
        .unlock(&mut manager, &mut b"une phrase pour urgence".to_vec(), 3)
        .unwrap();
    assert!(manager.policy().killed(Resource::Internet));
}

#[test]
fn embedded_app_keys_and_permissions_survive_a_remount_with_owner_isolation() {
    let mut manager = ApplicationManager::new();
    let mut runtime = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    runtime
        .provision(&mut manager, &mut b"a private local password".to_vec(), 0)
        .unwrap();
    runtime
        .bind_account(
            &mut manager,
            gen_system::account::VerifiedAccount {
                id: gen_system::account::AccountId([42; 32]),
            },
            0,
        )
        .unwrap();
    let notes = manager.launch(AppId::Notes, 1).unwrap();
    runtime
        .write_private(&manager, notes, 0, b"private note")
        .unwrap();
    let contacts = manager.launch(AppId::Contacts, 1).unwrap();
    assert_eq!(
        runtime.read_private(&manager, contacts, 0),
        Err(AppError::NotFound)
    );
    runtime
        .write_private(&manager, contacts, 0, b"private contact")
        .unwrap();
    runtime
        .set_permission(
            &mut manager,
            AppId::Phone,
            Resource::Cellular,
            Rule::new(Mode::Foreground, None),
            1,
        )
        .unwrap();
    runtime.lock(&mut manager, 2).unwrap();
    assert_eq!(
        runtime.read_private(&manager, notes, 0),
        Err(AppError::Locked)
    );
    let disk = runtime.into_device();
    assert!(
        !disk
            .0
            .iter()
            .flatten()
            .copied()
            .collect::<Vec<_>>()
            .windows(12)
            .any(|w| w == b"private note")
    );
    let mut runtime = Runtime::mount(disk).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .unlock(&mut manager, &mut b"a private local password".to_vec(), 0)
        .unwrap();
    let notes = manager.launch(AppId::Notes, 1).unwrap();
    let contacts = manager.launch(AppId::Contacts, 1).unwrap();
    assert_eq!(
        &**runtime.read_private(&manager, notes, 0).as_ref().unwrap(),
        b"private note"
    );
    assert_eq!(
        &**runtime
            .read_private(&manager, contacts, 0)
            .as_ref()
            .unwrap(),
        b"private contact"
    );
    assert_eq!(
        manager
            .policy()
            .rule(Subject::Phone, Resource::Cellular)
            .mode,
        Mode::Foreground
    );
    assert_eq!(
        manager
            .policy()
            .rule(Subject::Messages, Resource::Cellular)
            .mode,
        Mode::Deny
    );
}

#[test]
fn large_desktop_preferences_remain_encrypted_and_survive_lock_and_reboot() {
    let mut manager = ApplicationManager::new();
    let mut runtime = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    runtime
        .provision(&mut manager, &mut b"phrase pour arborescence".to_vec(), 0)
        .unwrap();
    runtime
        .bind_account(
            &mut manager,
            gen_system::account::VerifiedAccount {
                id: gen_system::account::AccountId([42; 32]),
            },
            0,
        )
        .unwrap();
    let mut preferences = vec![0x5a; DESKTOP_PREFERENCES_MAX_BYTES];
    preferences[..24].copy_from_slice(b"private folder hierarchy");
    runtime.write_preferences(&preferences).unwrap();
    assert_eq!(&**runtime.read_preferences().unwrap(), &preferences);
    assert_eq!(
        runtime.write_preferences(&vec![0; DESKTOP_PREFERENCES_MAX_BYTES + 1]),
        Err(AppError::Capacity)
    );
    runtime.lock(&mut manager, 1).unwrap();
    assert_eq!(runtime.read_preferences(), Err(AppError::Locked));
    let disk = runtime.into_device();
    assert!(
        !disk
            .0
            .iter()
            .any(|sector| sector.windows(24).any(|w| w == b"private folder hierarchy"))
    );
    let mut runtime = Runtime::mount(disk).unwrap();
    runtime
        .unlock(&mut manager, &mut b"phrase pour arborescence".to_vec(), 2)
        .unwrap();
    assert_eq!(&**runtime.read_preferences().unwrap(), &preferences);
}
