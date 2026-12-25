#[path = "support/notification_app.rs"]
mod fixture;
use gen_app_contract::{
    AppError, AppId, Text,
    notifications::{application::Command, management},
};
use gen_apps::ApplicationManager;
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::{
    Runtime,
    notifications::{
        Center,
        push::{Descriptor, Metadata},
    },
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
struct Disk {
    bytes: Rc<RefCell<Vec<[u8; SECTOR_SIZE]>>>,
    fail: Rc<Cell<bool>>,
}
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.bytes.borrow().len() as u64
    }
    fn read_sector(&mut self, n: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *out = *self
            .bytes
            .borrow()
            .get(n as usize)
            .ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, n: u64, b: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        if self.fail.get() {
            return Err(DeviceError::Failed);
        }
        *self
            .bytes
            .borrow_mut()
            .get_mut(n as usize)
            .ok_or(DeviceError::Bounds)? = *b;
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        if self.fail.get() {
            Err(DeviceError::Failed)
        } else {
            Ok(())
        }
    }
}
const UTC: u64 = 1_800_000_000;
fn enabled(
    runtime: &mut Runtime<Disk>,
    manager: &mut ApplicationManager,
    center: &mut Center,
) -> fixture::App {
    let app = fixture::App::new();
    app.install(runtime, manager, &app.bytes, 1);
    app.allow(runtime, manager, 1);
    center
        .manage(
            management::Request {
                generation: 1,
                epoch: 0,
                revision: center.revision(),
                command: management::Command::Push(true),
            },
            1,
        )
        .unwrap();
    app.register(runtime, manager, center, 1);
    app
}
fn capsule(
    application: AppId,
    descriptor: &Descriptor,
    generation: u64,
    sequence: u64,
) -> (Metadata, Vec<u8>) {
    let command = Command::PublishRegistered {
        channel: 1,
        generation,
        sequence,
        title: Text::literal("Private push sender"),
        body: Text::literal("Private push body"),
    };
    let mut out = [0; 250];
    let n = command.encode(&mut out).unwrap();
    let delivery = [sequence as u8; 32];
    let sealed =
        gen_crypto::receiver::seal(&descriptor.public, &descriptor.scope, &delivery, &out[..n])
            .unwrap();
    let metadata = Metadata {
        delivery,
        sequence,
        publisher_sequence: sequence,
        application,
        channel: 1,
        generation,
        expires: UTC + 1000,
        key_id: descriptor.key_id,
        digest: gen_crypto::digest(&sealed),
    };
    (metadata, sealed)
}
#[test]
fn locked_delivery_commits_before_receipt_and_reopen_imports_idempotently_with_real_crypto() {
    let bytes = Rc::new(RefCell::new(vec![[0; SECTOR_SIZE]; 8192]));
    let fail = Rc::new(Cell::new(false));
    let mut runtime = Runtime::format(Disk {
        bytes: bytes.clone(),
        fail: fail.clone(),
    })
    .unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .provision(&mut manager, &mut b"push fixture password".to_vec(), 0)
        .unwrap();
    let mut center = Center::default();
    let app = enabled(&mut runtime, &mut manager, &mut center);
    runtime.save_notifications(&center).unwrap();
    let generation = center.channel_generation(app.id, 1);
    let descriptor = runtime.prepare_push_reception().unwrap();
    runtime
        .configure_push_projection(&center.preferences())
        .unwrap();
    let (metadata, sealed) = capsule(app.id, &descriptor, generation, 1);
    runtime.lock(&mut manager, 2).unwrap();
    assert!(!runtime.unlocked());
    let receipt = runtime.save_sealed_push(metadata, &sealed, UTC).unwrap();
    assert_eq!(receipt.sequence, 1);
    assert_eq!(runtime.push_spool_count(), 1);
    assert_eq!(runtime.push_public_pending_count(), 1);
    assert_eq!(
        runtime.save_sealed_push(metadata, &sealed, UTC).unwrap(),
        receipt
    );
    assert_eq!(runtime.push_spool_count(), 1);
    let disk = bytes.borrow();
    let flattened: Vec<u8> = disk.iter().flat_map(|b| b.iter().copied()).collect();
    drop(disk);
    assert!(!flattened.windows(17).any(|b| b == b"Private push body"));
    assert_eq!(
        runtime.import_sealed_push(&manager, &mut center, UTC, 3),
        Err(AppError::Locked)
    );
    let mut runtime = Runtime::mount(runtime.into_device()).unwrap();
    assert_eq!(
        runtime.push_spool_count(),
        0,
        "no receiver before first unlock after reboot"
    );
    let mut manager = ApplicationManager::new();
    assert_eq!(
        runtime.save_sealed_push(metadata, &sealed, UTC),
        Err(AppError::Locked)
    );
    runtime
        .unlock(&mut manager, &mut b"push fixture password".to_vec(), 3)
        .unwrap();
    runtime.prepare_push_reception().unwrap();
    assert_eq!(runtime.push_spool_count(), 1);
    assert_eq!(
        runtime.push_public_pending_count(),
        0,
        "public visibility is denied until the authenticated policy is restored"
    );
    runtime
        .configure_push_projection(&center.preferences())
        .unwrap();
    let mut center = runtime.load_notifications().unwrap();
    assert!(
        runtime
            .import_sealed_push(&manager, &mut center, UTC, 3)
            .unwrap()
    );
    assert_eq!(runtime.push_spool_count(), 0);
    let entry = center.project(true, 3).entries[0].clone().unwrap();
    assert_eq!(entry.body.as_str(), "Private push body");
    assert_eq!(
        runtime.save_sealed_push(metadata, &sealed, UTC).unwrap(),
        receipt,
        "lost ACK is recognized even after capsule import"
    );
    assert_eq!(runtime.push_spool_count(), 0);
    center.dismiss(entry.token, 3).unwrap();
    runtime.save_notifications(&center).unwrap();
    assert!(
        !runtime
            .import_sealed_push(&manager, &mut center, UTC, 3)
            .unwrap()
    );
    assert!(center.project(true, 3).entries.iter().all(Option::is_none));
    runtime.revoke_push_reception();
    assert_eq!(
        runtime.save_sealed_push(metadata, &sealed, UTC),
        Err(AppError::Locked)
    );
}

#[test]
fn lock_policy_is_obeyed_and_invalid_remote_ciphertext_cannot_poison_the_inbox() {
    let mut runtime = Runtime::format(Disk {
        bytes: Rc::new(RefCell::new(vec![[0; SECTOR_SIZE]; 8192])),
        fail: Rc::new(Cell::new(false)),
    })
    .unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .provision(&mut manager, &mut b"push policy fixture".to_vec(), 0)
        .unwrap();
    let mut center = Center::default();
    let app = enabled(&mut runtime, &mut manager, &mut center);
    let key = center.preferences().channels[0].as_ref().unwrap().key;
    center
        .manage(
            management::Request {
                generation: 2,
                epoch: 0,
                revision: center.revision(),
                command: management::Command::SetPolicy(
                    key,
                    management::Policy {
                        on_lock: false,
                        ..management::Policy::DEFAULT
                    },
                ),
            },
            1,
        )
        .unwrap();
    let descriptor = runtime.prepare_push_reception().unwrap();
    runtime
        .configure_push_projection(&center.preferences())
        .unwrap();
    let (mut metadata, mut sealed) = capsule(app.id, &descriptor, key.generation, 1);
    let last = sealed.len() - 1;
    sealed[last] ^= 1;
    metadata.digest = gen_crypto::digest(&sealed);
    runtime.save_sealed_push(metadata, &sealed, UTC).unwrap();
    assert_eq!(runtime.push_public_pending_count(), 0);
    assert!(
        runtime
            .import_sealed_push(&manager, &mut center, UTC, 3)
            .unwrap()
    );
    assert_eq!(runtime.push_spool_count(), 0);
    assert!(center.project(true, 1).entries.iter().all(Option::is_none));
    let (metadata, sealed) = capsule(app.id, &descriptor, key.generation, 2);
    runtime.save_sealed_push(metadata, &sealed, UTC).unwrap();
    assert_eq!(runtime.push_public_pending_count(), 0);
    assert!(
        runtime
            .import_sealed_push(&manager, &mut center, UTC, 3)
            .unwrap()
    );
    assert_eq!(runtime.push_spool_count(), 0);
    assert_eq!(
        center.project(true, 1).entries[0].as_ref().unwrap().count,
        1
    );
    assert!(center.project(false, 1).entries.iter().all(Option::is_none));
}
#[test]
fn spool_is_bounded_distinct_and_failed_writes_cannot_produce_an_ack() {
    let fail = Rc::new(Cell::new(false));
    let mut runtime = Runtime::format(Disk {
        bytes: Rc::new(RefCell::new(vec![[0; SECTOR_SIZE]; 8192])),
        fail: fail.clone(),
    })
    .unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .provision(&mut manager, &mut b"push bounded fixture".to_vec(), 0)
        .unwrap();
    let mut center = Center::default();
    let app = enabled(&mut runtime, &mut manager, &mut center);
    let descriptor = runtime.prepare_push_reception().unwrap();
    for sequence in 1..=8 {
        let (metadata, sealed) = capsule(
            app.id,
            &descriptor,
            center.channel_generation(app.id, 1),
            sequence,
        );
        runtime.save_sealed_push(metadata, &sealed, UTC).unwrap();
    }
    assert_eq!(runtime.push_spool_count(), 8);
    assert!(!runtime.push_credit());
    let (metadata, sealed) = capsule(app.id, &descriptor, center.channel_generation(app.id, 1), 9);
    assert_eq!(
        runtime.save_sealed_push(metadata, &sealed, UTC),
        Err(AppError::Capacity)
    );
    runtime.revoke_push_reception();
    runtime.prepare_push_reception().unwrap();
    assert_eq!(runtime.push_spool_count(), 8);
    // A different scope's envelope cannot be accepted as this receiver's key.
    let mut bad = metadata;
    bad.key_id = [9; 32];
    assert_eq!(
        runtime.save_sealed_push(bad, &sealed, UTC),
        Err(AppError::Authentication)
    );
    // New empty fixture: a block error returns no receipt and retires writer.
    let mut runtime = Runtime::format(Disk {
        bytes: Rc::new(RefCell::new(vec![[0; SECTOR_SIZE]; 8192])),
        fail: fail.clone(),
    })
    .unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .provision(&mut manager, &mut b"push failed fixture".to_vec(), 0)
        .unwrap();
    let descriptor = runtime.prepare_push_reception().unwrap();
    let (metadata, sealed) = capsule(app.id, &descriptor, 1, 1);
    fail.set(true);
    assert_eq!(
        runtime.save_sealed_push(metadata, &sealed, UTC),
        Err(AppError::Storage)
    );
    assert!(!runtime.push_credit());
    assert!(!runtime.unlocked());
}

fn cross_account_reinstallation(legacy: bool) {
    use gen_system::account::{AccountId, VerifiedAccount};
    let password = b"cross account push fixture";
    let mut runtime = Runtime::format(Disk {
        bytes: Rc::new(RefCell::new(vec![[0; SECTOR_SIZE]; 8192])),
        fail: Rc::new(Cell::new(false)),
    })
    .unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .provision(&mut manager, &mut password.to_vec(), 0)
        .unwrap();
    let account = |byte| VerifiedAccount {
        id: AccountId([byte; 32]),
    };
    runtime
        .bind_account(&mut manager, account(0xbb), 0)
        .unwrap();
    let mut old_center = Center::default();
    let app = enabled(&mut runtime, &mut manager, &mut old_center);
    let old_generation = old_center.channel_generation(app.id, 1);
    let key = old_center.preferences().channels[0].as_ref().unwrap().key;
    let policy = management::Policy {
        banner: false,
        on_lock: false,
        ..management::Policy::DEFAULT
    };
    old_center
        .manage(
            management::Request {
                generation: 2,
                epoch: 0,
                revision: old_center.revision(),
                command: management::Command::SetPolicy(key, policy),
            },
            1,
        )
        .unwrap();
    old_center
        .application_command(
            app.id,
            &Command::PublishRegistered {
                channel: 1,
                generation: old_generation,
                sequence: 1,
                title: Text::literal("Old installation"),
                body: Text::literal("Never recover this content"),
            },
            1,
        )
        .unwrap();
    runtime.save_notifications(&old_center).unwrap();
    let upgrade = app.package(2);
    app.install(&mut runtime, &mut manager, &upgrade, 2);
    old_center = runtime.load_notifications().unwrap();
    assert!(runtime.notification_application_current(&old_center, app.id));
    assert_eq!(old_center.channel_generation(app.id, 1), old_generation);
    assert_eq!(
        old_center.preferences().channels[0]
            .as_ref()
            .unwrap()
            .policy,
        policy,
        "an upgrade preserves user choices and channel authority"
    );
    assert_eq!(
        old_center.project(true, 1).entries.iter().flatten().count(),
        1
    );
    if legacy {
        // Remove exactly the installation proof from a valid OGNC/4 channel.
        // OGNC/3 cannot establish whether uninstall happened in another account.
        let label_len = old_center.preferences().channels[0]
            .as_ref()
            .unwrap()
            .label
            .as_str()
            .len();
        let mut bytes = old_center.encode().unwrap().to_vec();
        let epoch_at = bytes.len() - 11 - (61 + label_len) + 51;
        bytes[4] = 3;
        bytes.drain(epoch_at..epoch_at + 8);
        old_center = Center::decode(&bytes).unwrap();
        assert!(!runtime.notification_application_current(&old_center, app.id));
        runtime.save_notifications(&old_center).unwrap();
    }
    let descriptor = runtime.prepare_push_reception().unwrap();
    let (metadata, sealed) = capsule(app.id, &descriptor, old_generation, 2);
    runtime.save_sealed_push(metadata, &sealed, UTC).unwrap();
    runtime
        .bind_account(&mut manager, account(0xaa), 3)
        .unwrap();
    runtime.uninstall(&mut manager, app.id, 4).unwrap();
    app.install(&mut runtime, &mut manager, &upgrade, 5);
    app.allow(&mut runtime, &mut manager, 5);
    assert!(
        !runtime.notification_application_current(&old_center, app.id),
        "a stale in-memory center is denied before a new projection"
    );
    runtime
        .bind_account(&mut manager, account(0xbb), 6)
        .unwrap();
    // Remount proves the incarnation survives reboot, independent of instance
    // generations and account-local channel counters.
    let mut runtime = Runtime::mount(runtime.into_device()).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .unlock(&mut manager, &mut password.to_vec(), 7)
        .unwrap();
    runtime.prepare_push_reception().unwrap();
    assert_eq!(runtime.push_spool_count(), 1);
    assert!(
        runtime
            .import_sealed_push(&manager, &mut old_center, UTC, 7)
            .unwrap()
    );
    assert_eq!(
        runtime.push_spool_count(),
        0,
        "an old capsule is retired without decryption/publication"
    );
    let projected = old_center.project_filtered(true, 2, true, true, |id| {
        runtime.notification_application_current(&old_center, id)
    });
    assert!(projected.entries.iter().all(Option::is_none));
    let mut current = runtime.load_notifications().unwrap();
    assert_eq!(current.channel_generation(app.id, 1), 0);
    assert!(current.project(true, 2).entries.iter().all(Option::is_none));
    app.register(&mut runtime, &mut manager, &mut current, 8);
    assert!(current.channel_generation(app.id, 1) > old_generation);
    let (metadata, sealed) = capsule(app.id, &descriptor, old_generation, 3);
    runtime.save_sealed_push(metadata, &sealed, UTC).unwrap();
    assert!(
        runtime
            .import_sealed_push(&manager, &mut current, UTC, 8)
            .unwrap()
    );
    assert!(current.project(true, 2).entries.iter().all(Option::is_none));
    assert_eq!(runtime.push_spool_count(), 0);
    let reloaded = runtime.load_notifications().unwrap();
    assert_eq!(
        reloaded.channel_generation(app.id, 1),
        current.channel_generation(app.id, 1)
    );
}

#[test]
fn other_account_reinstall_retires_channels_and_sealed_capsules_but_upgrade_preserves_policy() {
    cross_account_reinstallation(false);
}

#[test]
fn legacy_center_cannot_be_rebound_to_a_new_installation_in_another_account() {
    cross_account_reinstallation(true);
}
