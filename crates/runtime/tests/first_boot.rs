use gen_app_contract::{AppError, AppId};
use gen_apps::ApplicationManager;
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::Runtime;
use gen_storage::{ObjectStore, VolumeState};
use gen_system::{
    account::{AccountId, DataScope, Feature, Session, VerifiedAccount},
    credential::Method,
    setup::{BootPhase, Settings},
};
use std::{cell::Cell, rc::Rc};
#[derive(Clone)]
struct Disk {
    blocks: Vec<[u8; SECTOR_SIZE]>,
    writes: Rc<Cell<usize>>,
    fail: Rc<Cell<Option<usize>>>,
}
impl Disk {
    fn new() -> Self {
        Self {
            blocks: vec![[0; SECTOR_SIZE]; 8192],
            writes: Rc::new(Cell::new(0)),
            fail: Rc::new(Cell::new(None)),
        }
    }
}
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.blocks.len() as u64
    }
    fn read_sector(&mut self, index: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *out = *self.blocks.get(index as usize).ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, index: u64, input: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        if let Some(left) = self.fail.get() {
            if left == 0 {
                return Err(DeviceError::Failed);
            }
            self.fail.set(Some(left - 1));
        }
        *self
            .blocks
            .get_mut(index as usize)
            .ok_or(DeviceError::Bounds)? = *input;
        self.writes.set(self.writes.get() + 1);
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        if self.fail.get() == Some(0) {
            Err(DeviceError::Failed)
        } else {
            Ok(())
        }
    }
}
fn provision() -> (Box<Runtime<Disk>>, Box<ApplicationManager>) {
    let mut runtime = Runtime::format(Disk::new()).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .provision_device(
            &mut manager,
            Method::Pin,
            &mut b"87654321".to_vec(),
            Settings::DEFAULT,
            0,
        )
        .unwrap();
    (Box::new(runtime), Box::new(manager))
}
fn wifi_profile(id: u64) -> gen_hal::connectivity::wifi::SavedProfile {
    use gen_hal::connectivity::{
        Ssid, WifiSecurity,
        wifi::{Ipv4Config, ProfileId, SavedProfile},
    };
    SavedProfile {
        id: ProfileId(id),
        ssid: Ssid::new(b"private-ssid").unwrap(),
        security: WifiSecurity::Wpa2Personal,
        hidden: false,
        auto_connect: true,
        priority: 0,
        credential_id: Some(id),
        ipv4: Ipv4Config::Automatic,
    }
}
fn wifi_secret(bytes: &[u8]) -> gen_runtime::connectivity_profiles::WifiSecret {
    gen_runtime::connectivity_profiles::WifiSecret::Passphrase(zeroize::Zeroizing::new(
        bytes.to_vec(),
    ))
}
#[test]
fn wifi_profiles_are_scoped_persistent_encrypted_and_unavailable_while_locked() {
    use gen_hal::connectivity::{WifiCredential, wifi::ProfileId};
    let (mut runtime, mut manager) = provision();
    runtime.complete_setup(&mut manager, 0).unwrap();
    runtime
        .save_wifi_profile(wifi_profile(1), wifi_secret(b"wifi-secret-local"))
        .unwrap();
    runtime
        .set_wifi_auto_connect(gen_hal::connectivity::wifi::ProfileId(1), false)
        .unwrap();
    assert_eq!(
        runtime.set_wifi_auto_connect(gen_hal::connectivity::wifi::ProfileId(2), false),
        Err(AppError::NotFound)
    );
    runtime.lock(&mut manager, 1).unwrap();
    assert!(matches!(
        runtime.load_wifi_profiles(),
        Err(AppError::Locked)
    ));
    assert_eq!(
        runtime.save_wifi_profile(wifi_profile(2), wifi_secret(b"wifi-secret-locked")),
        Err(AppError::Locked)
    );
    let disk = runtime.into_device();
    let raw = disk.blocks.iter().flatten().copied().collect::<Vec<_>>();
    for secret in [&b"private-ssid"[..], &b"wifi-secret-local"[..]] {
        assert!(!raw.windows(secret.len()).any(|bytes| bytes == secret));
    }
    let (mut runtime, mut manager) = unlocked(disk, 2);
    assert!(
        !runtime
            .load_wifi_profiles()
            .unwrap()
            .profile(ProfileId(1))
            .unwrap()
            .auto_connect
    );
    assert!(
        matches!(runtime.load_wifi_profiles().unwrap().credential(ProfileId(1)), Ok(WifiCredential::Passphrase(bytes)) if bytes == b"wifi-secret-local")
    );
    runtime
        .bind_account(
            &mut manager,
            VerifiedAccount {
                id: AccountId([7; 32]),
            },
            3,
        )
        .unwrap();
    assert_eq!(
        runtime.load_wifi_profiles().unwrap().next_id(),
        Ok(ProfileId(1))
    );
    runtime
        .save_wifi_profile(wifi_profile(1), wifi_secret(b"wifi-secret-account"))
        .unwrap();
    runtime.sign_out(&mut manager, 4).unwrap();
    assert!(
        matches!(runtime.load_wifi_profiles().unwrap().credential(ProfileId(1)), Ok(WifiCredential::Passphrase(bytes)) if bytes == b"wifi-secret-local")
    );
    runtime.begin_temporary_session(&mut manager, 5).unwrap();
    assert_eq!(
        runtime.load_wifi_profiles().unwrap().next_id(),
        Ok(ProfileId(1))
    );
    runtime
        .save_wifi_profile(wifi_profile(1), wifi_secret(b"wifi-secret-temporary"))
        .unwrap();
    let disk = runtime.into_device();
    let (mut runtime, mut manager) = unlocked(disk, 6);
    assert!(
        matches!(runtime.load_wifi_profiles().unwrap().credential(ProfileId(1)), Ok(WifiCredential::Passphrase(bytes)) if bytes == b"wifi-secret-local")
    );
    runtime.forget_wifi_profile(ProfileId(1)).unwrap();
    let profiles = runtime.load_wifi_profiles().unwrap();
    assert!(matches!(
        profiles.credential(ProfileId(1)),
        Err(AppError::NotFound)
    ));
    assert_eq!(profiles.next_id(), Ok(ProfileId(2)));
    runtime
        .bind_account(
            &mut manager,
            VerifiedAccount {
                id: AccountId([7; 32]),
            },
            7,
        )
        .unwrap();
    assert!(
        matches!(runtime.load_wifi_profiles().unwrap().credential(ProfileId(1)), Ok(WifiCredential::Passphrase(bytes)) if bytes == b"wifi-secret-account")
    );
}
#[test]
fn wifi_profile_transaction_power_loss_keeps_a_complete_authenticated_generation() {
    use gen_hal::connectivity::{WifiCredential, wifi::ProfileId};
    let (mut runtime, mut manager) = provision();
    runtime.complete_setup(&mut manager, 0).unwrap();
    runtime
        .save_wifi_profile(wifi_profile(1), wifi_secret(b"wifi-secret-before"))
        .unwrap();
    let baseline = runtime.into_device();
    // Cipher, first/middle/last directory writes and final flush acknowledgement.
    for cut in [0, 1, 32, 128, 130, 140] {
        let disk = baseline.clone();
        let fault = disk.fail.clone();
        fault.set(None);
        let (mut runtime, _) = unlocked(disk, 1);
        fault.set(Some(cut));
        let result = runtime.save_wifi_profile(wifi_profile(1), wifi_secret(b"wifi-secret-after"));
        if result.is_err() {
            assert!(!runtime.unlocked(), "cut {cut}");
        }
        let disk = runtime.into_device();
        fault.set(None);
        let (mut runtime, _) = unlocked(disk, 2);
        let profiles = runtime.load_wifi_profiles().unwrap();
        let Ok(WifiCredential::Passphrase(bytes)) = profiles.credential(ProfileId(1)) else {
            panic!("missing credential at cut {cut}");
        };
        assert!(
            bytes == b"wifi-secret-before" || bytes == b"wifi-secret-after",
            "cut {cut}"
        );
        if result.is_ok() {
            assert_eq!(bytes, b"wifi-secret-after");
        }
        assert_eq!(profiles.next_id(), Ok(ProfileId(2)));
        assert_eq!(profiles.profiles().iter().flatten().count(), 1);
    }
}
fn unlocked(disk: Disk, now: u64) -> (Box<Runtime<Disk>>, Box<ApplicationManager>) {
    let mut r = Runtime::mount(disk).unwrap();
    let mut m = ApplicationManager::new();
    r.unlock(&mut m, &mut b"87654321".to_vec(), now).unwrap();
    (Box::new(r), Box::new(m))
}
#[test]
fn authenticated_unlock_restores_policy_without_revoking_the_public_lock_cover() {
    use gen_policy::{App, Mode, Resource, Rule};
    let (mut runtime, mut manager) = provision();
    runtime.complete_setup(&mut manager, 1).unwrap();
    let rule = Rule::new(Mode::Always, None);
    runtime
        .set_permission(&mut manager, AppId::Notes, Resource::DataShare, rule, 1)
        .unwrap();
    let lease = manager
        .trusted_policy_mut()
        .open(App::Notes, Resource::DataShare, 1)
        .unwrap();
    runtime.lock(&mut manager, 2).unwrap();
    let cover = manager.policy().privacy_revision();
    runtime
        .unlock(&mut manager, &mut b"87654321".to_vec(), 3)
        .unwrap();
    assert!(!manager.policy().locked());
    assert_eq!(manager.policy().privacy_revision(), cover);
    assert_eq!(manager.policy().rule(App::Notes, Resource::DataShare), rule);
    assert_eq!(
        manager
            .trusted_policy_mut()
            .authorize_widget_publication(App::Notes, &lease, 3),
        Err(gen_policy::Reason::Revoked)
    );
}
#[test]
fn power_preparation_locks_even_on_storage_failure_and_authenticated_settings_survive_reset() {
    use gen_system::power::AutoLock;
    let (mut runtime, mut manager) = provision();
    runtime.complete_setup(&mut manager, 1).unwrap();
    let settings = Settings {
        auto_lock: AutoLock::Minute,
        ..Settings::DEFAULT
    };
    runtime.save_system_settings(settings).unwrap();
    let disk = runtime.into_device();
    let fault = disk.fail.clone();
    let (mut runtime, mut manager) = unlocked(disk, 2);
    fault.set(Some(0));
    assert!(runtime.prepare_power(&mut manager, 3).is_err());
    assert!(!runtime.unlocked());
    assert!(manager.policy().locked());
    fault.set(None);
    let (mut runtime, mut manager) = unlocked(runtime.into_device(), 4);
    assert_eq!(runtime.system_settings(), settings);
    runtime.prepare_power(&mut manager, 5).unwrap();
    assert!(!runtime.unlocked());
    assert!(manager.policy().locked());
}
#[test]
fn graphics_extension_is_authenticated_survives_reboot_and_keeps_legacy_settings_readable() {
    use gen_system::graphics::Mode;
    let (mut r, mut manager) = provision();
    r.complete_setup(&mut manager, 1).unwrap();
    let settings = Settings {
        graphics: Mode::Balanced,
        ..Settings::DEFAULT
    };
    r.save_system_settings(settings).unwrap();
    let disk = r.into_device();
    let (r, _) = unlocked(disk.clone(), 2);
    assert_eq!(r.system_settings(), settings);
    let mut store = ObjectStore::mount(disk.clone()).unwrap();
    let boot = store
        .read(gen_storage::ObjectId(gen_crypto::digest(
            b"ogen.object.v1\0boot\0",
        )))
        .unwrap();
    let header = gen_crypto::VaultHeader::decode(&boot.bytes).unwrap();
    let vault = gen_crypto::LocalVault::unlock(&header, &mut b"87654321".to_vec()).unwrap();
    let sid = gen_storage::ObjectId(gen_crypto::digest(b"ogen.system.settings.v1"));
    let saved = store.read(sid).unwrap();
    let clear = vault
        .decrypt_record(None, &sid.0, saved.revision, &saved.bytes)
        .unwrap();
    assert_eq!(clear[4], 2);
    assert_eq!(clear[62], 0);
    let gid = gen_storage::ObjectId(gen_crypto::digest(b"ogen.system.graphics.v1"));
    let object = store.read(gid).unwrap();
    assert_ne!(&object.bytes[..16], &Mode::Balanced.encode_record());
    let mut corrupt = object.bytes.clone();
    corrupt[0] ^= 1;
    let mut tx = store.begin(4096).unwrap();
    tx.put(gid, &corrupt).unwrap();
    tx.commit().unwrap();
    let mut r = Runtime::mount(store.into_device()).unwrap();
    let mut manager = ApplicationManager::new();
    assert!(
        r.unlock(&mut manager, &mut b"87654321".to_vec(), 0)
            .is_err()
    );
    assert!(!r.unlocked());
    assert!(manager.policy().locked());
    // A previous version simply has no extension. It still opens in Maximum.
    let mut store = ObjectStore::mount(disk).unwrap();
    let mut tx = store.begin(4096).unwrap();
    tx.remove(gid);
    tx.commit().unwrap();
    let (r, _) = unlocked(store.into_device(), 3);
    assert_eq!(r.system_settings().graphics, Mode::Maximum);
}

#[test]
fn energy_preference_is_authenticated_survives_reboot_and_old_vaults_keep_normal_power() {
    let (mut r, mut manager) = provision();
    r.complete_setup(&mut manager, 1).unwrap();
    let settings = Settings {
        energy_saver: true,
        ..Settings::DEFAULT
    };
    r.save_system_settings(settings).unwrap();
    let disk = r.into_device();
    let (r, _) = unlocked(disk.clone(), 2);
    assert_eq!(r.system_settings(), settings);
    let id = gen_storage::ObjectId(gen_crypto::digest(b"ogen.system.energy.v1"));
    let mut store = ObjectStore::mount(disk.clone()).unwrap();
    let mut corrupted = store.read(id).unwrap().bytes;
    corrupted[0] ^= 1;
    let mut tx = store.begin(4096).unwrap();
    tx.put(id, &corrupted).unwrap();
    tx.commit().unwrap();
    let mut invalid = Runtime::mount(store.into_device()).unwrap();
    let mut manager = ApplicationManager::new();
    assert!(
        invalid
            .unlock(&mut manager, &mut b"87654321".to_vec(), 0)
            .is_err()
    );
    assert!(!invalid.unlocked());
    assert!(manager.policy().locked());
    let mut old = ObjectStore::mount(disk).unwrap();
    let mut tx = old.begin(4096).unwrap();
    tx.remove(id);
    tx.commit().unwrap();
    let (old, _) = unlocked(old.into_device(), 3);
    assert!(
        !old.system_settings().energy_saver,
        "only an authenticated extension can enable the policy after unlock"
    );
}
#[test]
fn initialization_resumes_locked_then_explicit_temporary_data_stays_ephemeral() {
    let (mut runtime, mut manager) = provision();
    assert!(manager.policy().locked());
    assert_eq!(runtime.projection().phase, BootPhase::Resume);
    assert!(manager.launch(AppId::Notes, 0).is_err());
    let recovery = runtime.pending_recovery().unwrap();
    assert_eq!(recovery.len(), 72);
    runtime.lock(&mut manager, 1).unwrap();
    let disk = runtime.into_device();
    let bytes = disk.blocks.iter().flatten().copied().collect::<Vec<_>>();
    assert!(!bytes.windows(72).any(|part| part == *recovery));
    assert!(!bytes.windows(8).any(|part| part == b"87654321"));
    let writes = disk.writes.clone();
    let (mut runtime, mut manager) = unlocked(disk, 0);
    assert!(manager.policy().locked());
    assert_eq!(*runtime.pending_recovery().unwrap(), *recovery);
    runtime.complete_setup(&mut manager, 0).unwrap();
    assert!(!manager.policy().locked());
    assert!(runtime.pending_recovery().is_err());
    runtime.begin_temporary_session(&mut manager, 0).unwrap();
    assert_eq!(runtime.data_scope(), Some(DataScope::Temporary));
    let notes = manager.launch(AppId::Notes, 1).unwrap();
    let before = writes.get();
    runtime
        .write_private(&manager, notes, 0, b"ephemeral secret")
        .unwrap();
    assert_eq!(writes.get(), before);
    runtime.lock(&mut manager, 2).unwrap();
    assert!(runtime.read_private(&manager, notes, 0).is_err());
    runtime
        .unlock(&mut manager, &mut b"87654321".to_vec(), 3)
        .unwrap();
    let notes = manager.launch(AppId::Notes, 3).unwrap();
    assert_eq!(
        &**runtime.read_private(&manager, notes, 0).unwrap(),
        b"ephemeral secret"
    );
    let (mut runtime, mut manager) = unlocked(runtime.into_device(), 0);
    let notes = manager.launch(AppId::Notes, 1).unwrap();
    assert_eq!(
        runtime.read_private(&manager, notes, 0),
        Err(AppError::NotFound)
    );
    assert!(runtime.setup_complete());
}
#[test]
fn local_data_persists_without_an_account_and_is_isolated_from_temporary_and_accounts() {
    let (mut runtime, mut manager) = provision();
    runtime.complete_setup(&mut manager, 0).unwrap();
    let scope = runtime.data_scope().unwrap();
    assert!(matches!(scope, DataScope::LocalPersistent(_)));
    assert_eq!(runtime.session(), Session::Guest);
    assert!(runtime.feature(Feature::PersistentData));
    assert!(runtime.feature(Feature::SaveContact));
    assert!(!runtime.feature(Feature::Cloud));
    let local = manager.launch(AppId::Notes, 1).unwrap();
    runtime
        .write_private(&manager, local, 0, b"local only")
        .unwrap();
    runtime.begin_temporary_session(&mut manager, 2).unwrap();
    assert!(runtime.read_private(&manager, local, 0).is_err());
    assert!(!runtime.feature(Feature::PersistentData));
    let temporary = manager.launch(AppId::Notes, 2).unwrap();
    assert_eq!(
        runtime.read_private(&manager, temporary, 0),
        Err(AppError::NotFound)
    );
    runtime
        .write_private(&manager, temporary, 0, b"temporary only")
        .unwrap();
    runtime.end_guest_session();
    assert!(runtime.read_private(&manager, temporary, 0).is_err());
    let (mut runtime, mut manager) = unlocked(runtime.into_device(), 0);
    assert_eq!(runtime.data_scope(), Some(scope));
    let local = manager.launch(AppId::Notes, 1).unwrap();
    assert_eq!(
        &**runtime.read_private(&manager, local, 0).unwrap(),
        b"local only"
    );
    runtime
        .bind_account(
            &mut manager,
            VerifiedAccount {
                id: AccountId([8; 32]),
            },
            2,
        )
        .unwrap();
    let account = manager.launch(AppId::Notes, 2).unwrap();
    assert_eq!(
        runtime.read_private(&manager, account, 0),
        Err(AppError::NotFound)
    );
    runtime
        .write_private(&manager, account, 0, b"account only")
        .unwrap();
    runtime.sign_out(&mut manager, 3).unwrap();
    let local = manager.launch(AppId::Notes, 3).unwrap();
    assert_eq!(
        &**runtime.read_private(&manager, local, 0).unwrap(),
        b"local only"
    );
    assert_eq!(runtime.data_scope(), Some(scope));
}
#[test]
fn signout_retains_account_ciphertext_but_revokes_instances_and_other_accounts() {
    let (mut runtime, mut manager) = provision();
    runtime.complete_setup(&mut manager, 0).unwrap();
    let a = AccountId([1; 32]);
    let b = AccountId([2; 32]);
    runtime
        .bind_account(&mut manager, VerifiedAccount { id: a }, 1)
        .unwrap();
    let notes = manager.launch(AppId::Notes, 1).unwrap();
    runtime
        .write_private(&manager, notes, 0, b"account A note")
        .unwrap();
    runtime.sign_out(&mut manager, 2).unwrap();
    assert!(runtime.read_private(&manager, notes, 0).is_err());
    assert_eq!(runtime.session(), Session::Guest);
    let guest = manager.launch(AppId::Notes, 2).unwrap();
    assert_eq!(
        runtime.read_private(&manager, guest, 0),
        Err(AppError::NotFound)
    );
    runtime
        .bind_account(&mut manager, VerifiedAccount { id: b }, 3)
        .unwrap();
    let other = manager.launch(AppId::Notes, 3).unwrap();
    assert_eq!(
        runtime.read_private(&manager, other, 0),
        Err(AppError::NotFound)
    );
    runtime
        .bind_account(&mut manager, VerifiedAccount { id: a }, 4)
        .unwrap();
    let own = manager.launch(AppId::Notes, 4).unwrap();
    assert_eq!(
        &**runtime.read_private(&manager, own, 0).unwrap(),
        b"account A note"
    );
    runtime.sign_out(&mut manager, 5).unwrap();
    let (mut runtime, mut manager) = unlocked(runtime.into_device(), 0);
    assert_eq!(runtime.session(), Session::Guest);
    runtime
        .bind_account(&mut manager, VerifiedAccount { id: a }, 1)
        .unwrap();
    let own = manager.launch(AppId::Notes, 1).unwrap();
    assert_eq!(
        &**runtime.read_private(&manager, own, 0).unwrap(),
        b"account A note"
    );
}
#[test]
fn finalization_power_loss_is_either_pending_or_complete_never_partial() {
    let (mut runtime, mut manager) = provision();
    runtime.lock(&mut manager, 1).unwrap();
    let baseline = runtime.into_device();
    // Cipher payload, first directory sector, middle, last sector, durable ack.
    for cut in [0, 1, 4, 32, 127, 129, 140] {
        let disk = baseline.clone();
        let fail = disk.fail.clone();
        fail.set(None);
        let (mut runtime, mut manager) = unlocked(disk, 0);
        fail.set(Some(cut));
        let result = runtime.complete_setup(&mut manager, 0);
        if result.is_err() {
            assert!(manager.policy().locked());
        }
        let disk = runtime.into_device();
        fail.set(None);
        let (mut runtime, manager) = unlocked(disk, 0);
        if runtime.setup_complete() {
            assert!(!manager.policy().locked());
            assert!(runtime.pending_recovery().is_err());
        } else {
            assert!(manager.policy().locked());
            assert_eq!(runtime.pending_recovery().unwrap().len(), 72);
        }
    }
}
#[test]
fn whole_volume_probe_rejects_data_behind_zeroed_headers_without_writes() {
    let mut disk = Disk::new();
    assert_eq!(ObjectStore::probe(&mut disk), Ok(VolumeState::Blank));
    disk.blocks.last_mut().unwrap()[511] = 42;
    let writes = disk.writes.clone();
    assert!(ObjectStore::probe(&mut disk).is_err());
    assert!(Runtime::format(disk).is_err());
    assert_eq!(writes.get(), 0);
}
#[test]
fn previous_crypto_generation_is_rejected_before_unlock_without_writing() {
    for version in [1, 2] {
        let mut store = ObjectStore::format(Disk::new()).unwrap();
        let id = gen_storage::ObjectId(gen_crypto::digest(b"ogen.object.v1\0boot\0"));
        let mut header = vec![0; if version == 1 { 264 } else { 280 }];
        header[..8].copy_from_slice(b"OGKV\x01\0\0\0");
        header[4] = version;
        let mut tx = store.begin(header.len()).unwrap();
        tx.put(id, &header).unwrap();
        tx.commit().unwrap();
        let disk = store.into_device();
        let writes = disk.writes.clone();
        let before = writes.get();
        assert!(matches!(Runtime::mount(disk), Err(AppError::Unsupported)));
        assert_eq!(writes.get(), before);
    }
}
#[test]
fn retired_credential_identifier_is_rejected_without_unlocking_or_reformatting() {
    let mut store = ObjectStore::format(Disk::new()).unwrap();
    let id = gen_storage::ObjectId(gen_crypto::digest(b"ogen.object.v1\0boot\0"));
    let mut header = vec![0; gen_crypto::BOOT_HEADER_BYTES + 16];
    header[..8].copy_from_slice(b"OGKV\x03\0\0\0");
    header[gen_crypto::BOOT_HEADER_BYTES] = 2;
    header[gen_crypto::BOOT_HEADER_BYTES + 1..gen_crypto::BOOT_HEADER_BYTES + 3]
        .copy_from_slice(&gen_crypto::CRYPTO_SUITE.to_be_bytes());
    let mut tx = store.begin(header.len()).unwrap();
    tx.put(id, &header).unwrap();
    tx.commit().unwrap();
    let disk = store.into_device();
    let writes = disk.writes.clone();
    let before = writes.get();
    assert!(matches!(Runtime::mount(disk), Err(AppError::Invalid)));
    assert_eq!(writes.get(), before);
}

#[test]
fn incorrect_attempt_delay_survives_reboot_and_does_not_follow_civil_time() {
    let (mut runtime, mut manager) = provision();
    runtime.complete_setup(&mut manager, 0).unwrap();
    runtime.lock(&mut manager, 1).unwrap();
    assert!(
        runtime
            .unlock(&mut manager, &mut b"12345678".to_vec(), 2)
            .is_err()
    );
    let mut runtime = Runtime::mount(runtime.into_device()).unwrap();
    assert_eq!(
        runtime.unlock(&mut manager, &mut b"87654321".to_vec(), 0),
        Err(AppError::Busy)
    );
    runtime
        .unlock(&mut manager, &mut b"87654321".to_vec(), 2)
        .unwrap();
}

#[test]
fn credential_change_recovery_and_accessibility_preserve_encrypted_configuration() {
    let (mut runtime, mut manager) = provision();
    let mut recovery = runtime.pending_recovery().unwrap();
    runtime.complete_setup(&mut manager, 0).unwrap();
    runtime
        .write_preferences_with_accessibility(b"desktop preferences", true, true)
        .unwrap();
    assert!(runtime.system_settings().reduced_motion);
    assert!(runtime.system_settings().high_contrast);
    runtime
        .change_credential(
            Method::Pattern,
            &mut b"87654321".to_vec(),
            &mut [0, 1, 2, 5, 4, 3],
            1,
        )
        .unwrap();
    runtime.lock(&mut manager, 2).unwrap();
    let mut runtime = Runtime::mount(runtime.into_device()).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .unlock(&mut manager, &mut [0, 1, 2, 5, 4, 3], 0)
        .unwrap();
    assert!(runtime.system_settings().reduced_motion);
    assert_eq!(
        &**runtime.read_preferences().unwrap(),
        b"desktop preferences"
    );
    runtime.lock(&mut manager, 1).unwrap();
    runtime
        .recover_credential(
            &mut manager,
            &mut recovery,
            Method::Pin,
            &mut b"12349876".to_vec(),
            2,
        )
        .unwrap();
    assert!(recovery.iter().all(|v| *v == 0));
    assert!(runtime.setup_complete());
    runtime.lock(&mut manager, 3).unwrap();
    let mut runtime = Runtime::mount(runtime.into_device()).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .unlock(&mut manager, &mut b"12349876".to_vec(), 0)
        .unwrap();
    assert!(runtime.system_settings().high_contrast);
    assert_eq!(
        &**runtime.read_preferences().unwrap(),
        b"desktop preferences"
    );
}
#[test]
fn storage_transaction_does_not_put_large_directory_snapshots_on_the_service_stack() {
    assert!(std::mem::size_of::<gen_storage::Transaction<'_, Disk>>() < 128);
    assert!(std::mem::size_of::<ObjectStore<Disk>>() < 256);
}
#[test]
fn an_occupied_store_without_a_boot_registry_is_not_a_first_installation() {
    let mut store = ObjectStore::format(Disk::new()).unwrap();
    let mut tx = store.begin(512).unwrap();
    tx.put(gen_storage::ObjectId([3; 32]), b"existing unrelated object")
        .unwrap();
    tx.commit().unwrap();
    assert!(matches!(
        Runtime::mount(store.into_device()),
        Err(AppError::Storage)
    ));
}
#[test]
fn missing_authenticated_configuration_or_account_binding_never_downgrades_to_legacy() {
    let (mut r, mut m) = provision();
    r.complete_setup(&mut m, 0).unwrap();
    r.bind_account(
        &mut m,
        VerifiedAccount {
            id: AccountId([7; 32]),
        },
        1,
    )
    .unwrap();
    r.lock(&mut m, 2).unwrap();
    let original = r.into_device();
    for missing in [
        b"ogen.system.settings.v1".as_slice(),
        b"ogen.account.binding.v1",
        b"ogen.account.scopes.v1",
    ] {
        let mut store = ObjectStore::mount(original.clone()).unwrap();
        let mut tx = store.begin(512).unwrap();
        tx.remove(gen_storage::ObjectId(gen_crypto::digest(missing)));
        tx.commit().unwrap();
        let mut r = Runtime::mount(store.into_device()).unwrap();
        let mut m = ApplicationManager::new();
        assert_eq!(
            r.unlock(&mut m, &mut b"87654321".to_vec(), 0),
            Err(AppError::Storage)
        );
        assert!(!r.unlocked());
        assert!(m.policy().locked());
    }
}
#[test]
fn provision_tool_and_credential_change_commit_authenticated_settings() {
    let mut r = Runtime::format(Disk::new()).unwrap();
    let mut m = ApplicationManager::new();
    r.provision(&mut m, &mut b"legacy-passphrase".to_vec(), 0)
        .unwrap();
    r.change_credential(
        Method::Pin,
        &mut b"legacy-passphrase".to_vec(),
        &mut b"87654321".to_vec(),
        1,
    )
    .unwrap();
    r.lock(&mut m, 2).unwrap();
    let (mut r, m) = unlocked(r.into_device(), 0);
    assert!(r.setup_complete());
    assert!(!m.policy().locked());
    assert!(r.pending_recovery().is_err());
}
#[test]
fn home_tree_is_private_atomic_and_reopens_only_after_unlock() {
    use gen_system::terminal::FileOp::*;
    let (mut r, mut m) = provision();
    r.complete_setup(&mut m, 0).unwrap();
    let path = "/home/Documents/privé";
    r.home(Mkdir(path)).unwrap();
    r.home(Write(
        "/home/Documents/privé/a",
        "contenu-local-privé",
        false,
    ))
    .unwrap();
    r.home(Write("/home/Documents/privé/a", "!", true)).unwrap();
    r.home(Move(path, "/home/projet")).unwrap();
    assert!(r.home(Remove("/home/projet")).is_err());
    r.home(Copy("/home/projet/a", "/home/b")).unwrap();
    assert!(r.home(Copy("/home/projet/a", "/home/b")).is_err());
    for name in [
        "/",
        "/home/..",
        "/home/../../../apps",
        "/home//a",
        "/home/.",
        "/home/unsafe\nname",
        "/tmp/public",
        "/home/dir\u{202e}txt",
    ] {
        assert!(r.home(Write(name, "bad", false)).is_err(), "{name:?}");
    }
    assert!(
        r.home(Write("/home/b", &"a".repeat(gen_crypto::MAX_RECORD), true))
            .is_err()
    );
    r.lock(&mut m, 1).unwrap();
    assert_eq!(r.home(List("/home")), Err(AppError::Locked));
    let disk = r.into_device();
    let raw = disk.blocks.iter().flatten().copied().collect::<Vec<_>>();
    for word in ["contenu-local-privé", "/home/projet"] {
        assert!(!raw.windows(word.len()).any(|s| s == word.as_bytes()));
    }
    let (mut r, _) = unlocked(disk, 2);
    assert_eq!(
        &**r.home(Read("/home/projet/a")).unwrap(),
        "contenu-local-privé!"
    );
    assert_eq!(&**r.home(Read("/home/b")).unwrap(), "contenu-local-privé!");
    r.home(Remove("/home/projet/a")).unwrap();
    r.home(Remove("/home/projet")).unwrap();
    assert_eq!(r.home(Read("/home/projet/a")), Err(AppError::NotFound));
}
#[test]
fn admin_review_is_bound_to_login_command_and_registry_and_shares_the_retry_budget() {
    use gen_runtime::authorization::Context;
    use gen_system::{
        credential::Secret,
        terminal::{Administrative, Ticket},
    };
    let (mut r, mut m) = provision();
    r.complete_setup(&mut m, 0).unwrap();
    let secret = |v: &str| {
        let mut s = Secret::new();
        for c in v.chars() {
            s.push_char(c).unwrap()
        }
        s
    };
    let c = Context {
        epoch: 7,
        registry_revision: m.revision(),
        ticket: Ticket {
            tab: 1,
            session: 2,
            command: 3,
        },
    };
    let op = Administrative::Energy(true);
    for changed in [
        Context { epoch: 8, ..c },
        Context {
            registry_revision: 99,
            ..c
        },
        Context {
            ticket: Ticket { tab: 0, ..c.ticket },
            ..c
        },
    ] {
        let proof = r.admin_challenge(c, op, 2).unwrap();
        assert!(matches!(
            r.verify_admin(proof, changed, secret("87654321"), 2),
            Err(AppError::StaleInstance)
        ));
    }
    let proof = r.admin_challenge(c, op, 3).unwrap();
    assert!(matches!(
        r.verify_admin(proof, c, secret("87654321"), 63),
        Err(AppError::StaleInstance)
    ));
    let proof = r.admin_challenge(c, op, 64).unwrap();
    assert!(matches!(
        r.verify_admin(proof, c, secret("87654322"), 65),
        Err(AppError::Authentication)
    ));
    assert!(matches!(r.admin_challenge(c, op, 66), Err(AppError::Busy)));
    let proof = r.admin_challenge(c, op, 68).unwrap();
    let permit = r.verify_admin(proof, c, secret("87654321"), 69).unwrap();
    assert_eq!(permit.consume(&r, c, 70), Ok(op));
    let proof = r.admin_challenge(c, op, 70).unwrap();
    let permit = r.verify_admin(proof, c, secret("87654321"), 71).unwrap();
    assert_eq!(permit.consume(&r, c, 70), Err(AppError::StaleInstance));
    let proof = r.admin_challenge(c, op, 71).unwrap();
    r.lock(&mut m, 72).unwrap();
    assert!(r.admin_challenge(c, op, 73).is_err());
    r.unlock(&mut m, &mut b"87654321".to_vec(), 74).unwrap();
    assert!(matches!(
        r.verify_admin(proof, c, secret("87654321"), 75),
        Err(AppError::StaleInstance)
    ));
    let pending = r.admin_challenge(c, op, 76).unwrap();
    r.begin_temporary_session(&mut m, 76).unwrap();
    assert!(r.home(gen_system::terminal::FileOp::List("/home")).is_err());
    assert!(r.admin_challenge(c, op, 76).is_err());
    // Returning to the same local profile must not resurrect its prior challenge.
    r.sign_out(&mut m, 77).unwrap();
    assert!(matches!(
        r.verify_admin(pending, c, secret("87654321"), 78),
        Err(AppError::StaleInstance)
    ));
}

#[test]
fn shared_copy_is_scoped_to_one_instance_grant_and_deadline() {
    use gen_app_contract::{Mode, Resource, Rule};
    use gen_system::terminal::FileOp::Write;
    let (mut r, mut m) = provision();
    r.complete_setup(&mut m, 0).unwrap();
    let path = "/home/note";
    let app = AppId::Notes;
    r.home(Write(path, "original", false)).unwrap();
    let notes = m.launch(app, 1).unwrap();
    assert!(r.share_document(&m, app, path, 1).is_err());
    m.trusted_policy_mut()
        .set_rule(
            notes.subject,
            Resource::FilesRead,
            Rule::new(Mode::Foreground, None),
            2,
        )
        .unwrap();
    r.share_document(&m, app, path, 2).unwrap();
    r.home(Write(path, "modifié", false)).unwrap();
    let other = m.launch(AppId::Atlas, 3).unwrap();
    assert!(r.read_shared_document(&mut m, other, 4096, 3).is_err());
    assert!(r.read_shared_document(&mut m, notes, 4096, 3).is_err());
    m.resume(app, 4).unwrap();
    assert!(r.read_shared_document(&mut m, notes, 2, 4).is_err());
    assert_eq!(
        &**r.read_shared_document(&mut m, notes, 4096, 4).unwrap(),
        b"original"
    );
    assert!(r.read_shared_document(&mut m, notes, 4096, 4).is_err());
    r.share_document(&m, app, path, 5).unwrap();
    assert!(r.read_shared_document(&mut m, notes, 4096, 65).is_err());
    r.share_document(&m, app, path, 66).unwrap();
    let next = m.launch(app, 67).unwrap();
    assert!(r.read_shared_document(&mut m, next, 4096, 67).is_err());
    m.trusted_policy_mut()
        .set_rule(
            next.subject,
            Resource::FilesRead,
            Rule::new(Mode::Foreground, Some(69)),
            68,
        )
        .unwrap();
    r.share_document(&m, app, path, 68).unwrap();
    assert_eq!(r.expire_document(&m, 68), Some(69));
    assert_eq!(r.expire_document(&m, 69), None);
    m.trusted_policy_mut()
        .set_rule(
            next.subject,
            Resource::FilesRead,
            Rule::new(Mode::Foreground, None),
            69,
        )
        .unwrap();
    assert!(r.read_shared_document(&mut m, next, 4096, 69).is_err());
    m.trusted_policy_mut()
        .set_rule(
            next.subject,
            Resource::FilesRead,
            Rule::new(Mode::Once, None),
            69,
        )
        .unwrap();
    r.share_document(&m, app, path, 69).unwrap();
    assert!(r.read_shared_document(&mut m, next, 4096, 69).is_ok());
    assert!(r.share_document(&m, app, path, 69).is_err());
    m.trusted_policy_mut()
        .set_rule(
            next.subject,
            Resource::FilesRead,
            Rule::new(Mode::Foreground, None),
            69,
        )
        .unwrap();
    r.share_document(&m, app, path, 69).unwrap();
    r.lock(&mut m, 69).unwrap();
    assert!(r.read_shared_document(&mut m, next, 4096, 69).is_err());
}
