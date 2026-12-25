#[path = "../../package/tests/support/mod.rs"]
mod elf;
use gen_app_contract::{AppError, AppId, AppInstanceId, Text, project_credentials::Scope};
use gen_apps::ApplicationManager;
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::{
    Runtime,
    project_credentials::{Authorization, Resolved},
};
use gen_studio::{Authentication, Connection, Id, Project, Transport};
use std::{cell::Cell, rc::Rc};
#[derive(Clone)]
struct Disk {
    blocks: Vec<[u8; SECTOR_SIZE]>,
    fail: Rc<Cell<Option<usize>>>,
    fail_flush: Rc<Cell<bool>>,
}
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.blocks.len() as u64
    }
    fn read_sector(&mut self, n: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *out = *self.blocks.get(n as usize).ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, n: u64, bytes: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        if let Some(left) = self.fail.get() {
            if left == 0 {
                return Err(DeviceError::Failed);
            }
            self.fail.set(Some(left - 1));
        }
        *self.blocks.get_mut(n as usize).ok_or(DeviceError::Bounds)? = *bytes;
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        if self.fail.get() == Some(0) || self.fail_flush.get() {
            Err(DeviceError::Failed)
        } else {
            Ok(())
        }
    }
}
const PASSWORD: &[u8] = b"credential fixture password";
fn provision() -> (Runtime<Disk>, ApplicationManager, AppInstanceId, Project) {
    let mut r = Runtime::format(Disk {
        blocks: vec![[0; SECTOR_SIZE]; 32768],
        fail: Rc::new(Cell::new(None)),
        fail_flush: Rc::new(Cell::new(false)),
    })
    .unwrap();
    let mut a = ApplicationManager::new();
    r.provision(&mut a, &mut PASSWORD.to_vec(), 0).unwrap();
    a.admit_studio(0).unwrap();
    let instance = a.launch(AppId::Studio, 0).unwrap();
    let mut p = Project::new([0x71; 32], "org.test.credentials", "Credentials fixture").unwrap();
    p.serial = 5;
    p.connections.push(Connection {
        id: Id(4),
        provider: Id(3),
        name: Text::literal("Backend"),
        transport: Transport::Http,
        host: Text::literal("api.example.invalid"),
        port: 443,
        tls: true,
        allow_cleartext: false,
        authentication: Authentication::Basic(7),
    });
    r.save_project(&p, None).unwrap();
    (r, a, instance, p)
}
fn prepare(
    r: &mut Runtime<Disk>,
    a: &ApplicationManager,
    i: AppInstanceId,
    p: &Project,
    token: u64,
) -> Authorization {
    r.prepare_project_credential(a, i, p, Id(4), 8, token)
        .unwrap()
}
fn scope(i: AppInstanceId, p: &Project) -> Scope {
    Scope {
        application: AppId::Studio,
        instance: i,
        epoch: 8,
        project: p.id,
        revision: p.revision,
        connection: 4,
        slot: 7,
    }
}
fn check(
    r: &mut Runtime<Disk>,
    a: &ApplicationManager,
    i: AppInstanceId,
    p: &Project,
    user: &str,
    pass: &str,
) {
    let Resolved::Basic {
        slot,
        username,
        password,
    } = r
        .resolve_project_credential(a, scope(i, p), &p.connections[0], 8)
        .unwrap()
    else {
        panic!("wrong credential type")
    };
    assert_eq!(slot, 7);
    assert_eq!(username.as_str(), user);
    assert_eq!(password.as_str(), pass);
}
#[test]
fn encrypted_credentials_remount_and_reuse_exact_endpoint_after_cosmetic_revision() {
    let (mut r, a, i, mut p) = provision();
    let grant = prepare(&mut r, &a, i, &p, 1);
    assert_eq!(grant.request().stored_revision, 0);
    r.save_project_credential(
        &a,
        &grant,
        &p,
        8,
        b"fixture-user",
        b"private-network-password",
    )
    .unwrap();
    check(
        &mut r,
        &a,
        i,
        &p,
        "fixture-user",
        "private-network-password",
    );
    assert_eq!(
        r.save_project_credential(&a, &grant, &p, 8, b"stale", b"stale"),
        Err(AppError::Busy)
    );
    p.revision += 1;
    p.name = Text::literal("Cosmetic rename");
    r.save_project(&p, Some(1)).unwrap();
    check(
        &mut r,
        &a,
        i,
        &p,
        "fixture-user",
        "private-network-password",
    );
    let disk = r.into_device();
    let raw: Vec<_> = disk.blocks.iter().flatten().copied().collect();
    for secret in [b"fixture-user".as_slice(), b"private-network-password"] {
        assert!(!raw.windows(secret.len()).any(|v| v == secret));
    }
    let mut r = Runtime::mount(disk).unwrap();
    let mut a = ApplicationManager::new();
    r.unlock(&mut a, &mut PASSWORD.to_vec(), 0).unwrap();
    a.admit_studio(0).unwrap();
    let i = a.launch(AppId::Studio, 0).unwrap();
    check(
        &mut r,
        &a,
        i,
        &p,
        "fixture-user",
        "private-network-password",
    );
    let replacement = prepare(&mut r, &a, i, &p, 2);
    assert_ne!(replacement.request().stored_revision, 0);
    r.delete_project_credential(&a, &replacement, &p, 8)
        .unwrap();
    assert!(matches!(
        r.resolve_project_credential(&a, scope(i, &p), &p.connections[0], 8),
        Err(AppError::NotFound)
    ));
}
#[test]
fn scope_epoch_account_project_destination_and_kind_are_revalidated() {
    let (mut r, mut a, i, p) = provision();
    let auth = prepare(&mut r, &a, i, &p, 1);
    r.save_project_credential(&a, &auth, &p, 8, b"fixture", b"private")
        .unwrap();
    let auth = prepare(&mut r, &a, i, &p, 2);
    assert_eq!(
        r.save_project_credential(&a, &auth, &p, 9, b"x", b"x"),
        Err(AppError::Denied)
    );
    let mut modified = p.clone();
    modified.revision += 1;
    assert_eq!(
        r.save_project_credential(&a, &auth, &modified, 8, b"x", b"x"),
        Err(AppError::Denied)
    );
    for change in 0..4 {
        let mut c = p.connections[0].clone();
        match change {
            0 => c.host = Text::literal("different.example.invalid"),
            1 => c.port = 8443,
            2 => c.authentication = Authentication::Bearer(7),
            _ => c.tls = false,
        };
        assert!(
            r.resolve_project_credential(&a, scope(i, &p), &c, 8)
                .is_err()
        );
    }
    let mut other = scope(i, &p);
    other.project = [0x72; 32];
    assert!(matches!(
        r.resolve_project_credential(&a, other, &p.connections[0], 8),
        Err(AppError::NotFound)
    ));
    let mut other = scope(i, &p);
    other.application = AppId::Notes;
    assert!(matches!(
        r.resolve_project_credential(&a, other, &p.connections[0], 8),
        Err(AppError::Denied)
    ));
    r.bind_account(
        &mut a,
        gen_system::account::VerifiedAccount {
            id: gen_system::account::AccountId([0x42; 32]),
        },
        0,
    )
    .unwrap();
    assert!(
        r.save_project_credential(&a, &auth, &p, 8, b"x", b"x")
            .is_err()
    );
    let i = a.launch(AppId::Studio, 0).unwrap();
    assert!(matches!(
        r.resolve_project_credential(&a, scope(i, &p), &p.connections[0], 8),
        Err(AppError::NotFound)
    ));
}
#[test]
fn source_pruning_delete_capacity_and_record_boundaries_are_real() {
    let (mut r, a, i, mut p) = provision();
    let mut auth = prepare(&mut r, &a, i, &p, 1);
    assert_eq!(
        r.save_project_credential(&a, &auth, &p, 8, b"bad:user", b"private"),
        Err(AppError::Invalid)
    );
    assert_eq!(
        r.save_project_credential(&a, &auth, &p, 8, b"user", b"header\r\ninjection"),
        Err(AppError::Invalid)
    );
    assert_eq!(
        r.save_project_credential(&a, &auth, &p, 8, b"user", &[b'a'; 1025]),
        Err(AppError::Capacity)
    );
    r.save_project_credential(&a, &auth, &p, 8, &[b'u'; 253], &[b'p'; 1024])
        .unwrap();
    check(&mut r, &a, i, &p, &"u".repeat(253), &"p".repeat(1024));
    p.revision += 1;
    p.connections.clear();
    r.save_project(&p, Some(1)).unwrap();
    p.revision += 1;
    p.connections.push(Connection {
        id: Id(4),
        provider: Id(3),
        name: Text::literal("Backend"),
        transport: Transport::Http,
        host: Text::literal("api.example.invalid"),
        port: 443,
        tls: true,
        allow_cleartext: false,
        authentication: Authentication::Basic(7),
    });
    r.save_project(&p, Some(2)).unwrap();
    auth = prepare(&mut r, &a, i, &p, 2);
    assert_eq!(auth.request().stored_revision, 0);
    r.save_project_credential(&a, &auth, &p, 8, b"user", b"again")
        .unwrap();
    r.delete_project(p.id, 3).unwrap();
    let auth = prepare(&mut r, &a, i, &p, 3);
    assert_eq!(auth.request().stored_revision, 0);
    // All 32 connection slots can be reused after pruning; the fixed capacity is
    // checked before any write and is not increased for the test.
    for n in 0..32 {
        let mut q = p.clone();
        q.id = [(n + 1) as u8; 32];
        let auth = prepare(&mut r, &a, i, &q, 10 + n);
        r.save_project_credential(&a, &auth, &q, 8, b"user", b"slot")
            .unwrap();
    }
    let mut q = p.clone();
    q.id = [0xff; 32];
    assert!(matches!(
        r.prepare_project_credential(&a, i, &q, Id(4), 8, 50),
        Err(AppError::Capacity)
    ));
}
#[test]
fn interrupted_replace_preserves_committed_secret_and_revokes_local_authority() {
    let (mut r, a, i, p) = provision();
    let auth = prepare(&mut r, &a, i, &p, 1);
    r.save_project_credential(&a, &auth, &p, 8, b"user", b"committed")
        .unwrap();
    let auth = prepare(&mut r, &a, i, &p, 2);
    let disk = r.into_device();
    let fail = disk.fail.clone();
    let mut r = Runtime::mount(disk).unwrap();
    let mut a = ApplicationManager::new();
    r.unlock(&mut a, &mut PASSWORD.to_vec(), 0).unwrap();
    a.admit_studio(0).unwrap();
    let i = a.launch(AppId::Studio, 0).unwrap();
    // Re-establish a current authorization after remount instead of reusing an
    // old principal; storage revision remains the same across a normal remount.
    let auth = prepare(&mut r, &a, i, &p, auth.request().token);
    fail.set(Some(1));
    assert!(
        r.save_project_credential(&a, &auth, &p, 8, b"user", b"uncommitted")
            .is_err()
    );
    assert!(!r.unlocked());
    fail.set(None);
    let mut r = Runtime::mount(r.into_device()).unwrap();
    let mut a = ApplicationManager::new();
    r.unlock(&mut a, &mut PASSWORD.to_vec(), 0).unwrap();
    a.admit_studio(0).unwrap();
    let i = a.launch(AppId::Studio, 0).unwrap();
    check(&mut r, &a, i, &p, "user", "committed");
}
#[test]
fn installed_credentials_are_separate_from_preview_retained_and_explicitly_erased() {
    let (mut r, mut a, i, p) = provision();
    let source = prepare(&mut r, &a, i, &p, 1);
    r.save_project_credential(&a, &source, &p, 8, b"source", b"preview-only")
        .unwrap();
    let package = r.build_project(p.id, p.revision, &elf::valid()).unwrap();
    let review = r.review(&a, &package).unwrap();
    r.approve_publisher(
        &a,
        gen_runtime::Publisher {
            fingerprint: review.publisher,
            label: Text::literal("Local author fixture"),
        },
    )
    .unwrap();
    let review = r.review(&a, &package).unwrap();
    let id = r.install(&mut a, &package, &review, 0).unwrap();
    let instance = a.launch(id, 0).unwrap();
    let target = Scope {
        application: id,
        instance,
        ..scope(i, &p)
    };
    assert!(matches!(
        r.resolve_project_credential(&a, target, &p.connections[0], 8),
        Err(AppError::NotFound)
    ));
    let authorization = r
        .prepare_project_credential(&a, instance, &p, Id(4), 8, 2)
        .unwrap();
    r.save_project_credential(&a, &authorization, &p, 8, b"installed", b"installed-only")
        .unwrap();
    r.uninstall(&mut a, id, 0).unwrap();
    let review = r.review(&a, &package).unwrap();
    r.install(&mut a, &package, &review, 0).unwrap();
    let instance = a.launch(id, 0).unwrap();
    let target = Scope {
        application: id,
        instance,
        ..scope(i, &p)
    };
    let Resolved::Basic {
        username, password, ..
    } = r
        .resolve_project_credential(&a, target, &p.connections[0], 8)
        .unwrap()
    else {
        panic!("wrong type")
    };
    assert_eq!(username.as_str(), "installed");
    assert_eq!(password.as_str(), "installed-only");
    r.uninstall(&mut a, id, 0).unwrap();
    r.erase_retained_project_data(id).unwrap();
    let review = r.review(&a, &package).unwrap();
    r.install(&mut a, &package, &review, 0).unwrap();
    let instance = a.launch(id, 0).unwrap();
    let target = Scope {
        application: id,
        instance,
        ..scope(i, &p)
    };
    assert!(matches!(
        r.resolve_project_credential(&a, target, &p.connections[0], 8),
        Err(AppError::NotFound)
    ));
    let i = a.launch(AppId::Studio, 0).unwrap();
    check(&mut r, &a, i, &p, "source", "preview-only");
}
#[test]
fn program_updates_prune_every_scope_preserve_unchanged_access_and_retire_old_authorizations() {
    let (mut r, mut a, studio, p1) = provision();
    let mut versions = Vec::new();
    let mut p = p1.clone();
    for version in 1..=5 {
        if version > 1 {
            p.revision += 1;
            p.version = version;
        }
        match version {
            2 => p.name = Text::literal("Cosmetic application update"),
            3 => p.connections.clear(),
            4 => {
                p.serial = 36;
                for id in 4..36 {
                    let mut connection = p1.connections[0].clone();
                    connection.id = Id(id);
                    p.connections.push(connection);
                }
            }
            5 => {
                p.id = [0x7a; 32];
                p.revision = 1;
                p.connections = vec![p1.connections[0].clone()];
            }
            _ => {}
        }
        if version > 1 {
            r.save_project(
                &p,
                if version == 5 {
                    None
                } else {
                    Some(p.revision - 1)
                },
            )
            .unwrap();
        }
        let package = r.build_project(p.id, p.revision, &elf::valid()).unwrap();
        versions.push((p.clone(), package));
    }
    let review = r.review(&a, &versions[0].1).unwrap();
    r.approve_publisher(
        &a,
        gen_runtime::Publisher {
            fingerprint: review.publisher,
            label: Text::literal("Update author fixture"),
        },
    )
    .unwrap();
    let review = r.review(&a, &versions[0].1).unwrap();
    let app = r.install(&mut a, &versions[0].1, &review, 0).unwrap();
    let instance = a.launch(app, 0).unwrap();
    let authorization = r
        .prepare_project_credential(&a, instance, &p1, Id(4), 8, 1)
        .unwrap();
    r.save_project_credential(&a, &authorization, &p1, 8, b"local", b"local-access")
        .unwrap();
    let account = || gen_system::account::VerifiedAccount {
        id: gen_system::account::AccountId([0x55; 32]),
    };
    r.bind_account(&mut a, account(), 0).unwrap();
    let instance = a.launch(app, 0).unwrap();
    let authorization = r
        .prepare_project_credential(&a, instance, &p1, Id(4), 8, 2)
        .unwrap();
    r.save_project_credential(&a, &authorization, &p1, 8, b"account", b"account-access")
        .unwrap();
    let stale = r
        .prepare_project_credential(&a, instance, &p1, Id(4), 8, 3)
        .unwrap();
    let review = r.review(&a, &versions[1].1).unwrap();
    r.install(&mut a, &versions[1].1, &review, 0).unwrap();
    assert_eq!(
        r.save_project_credential(&a, &stale, &p1, 8, b"stale", b"stale"),
        Err(AppError::StaleInstance)
    );
    let p2 = &versions[1].0;
    let instance = a.launch(app, 0).unwrap();
    let target = Scope {
        application: app,
        instance,
        ..scope(studio, p2)
    };
    let Resolved::Basic {
        username, password, ..
    } = r
        .resolve_project_credential(&a, target, &p2.connections[0], 8)
        .unwrap()
    else {
        panic!("type")
    };
    assert_eq!(username.as_str(), "account");
    assert_eq!(password.as_str(), "account-access");
    r.sign_out(&mut a, 0).unwrap();
    let instance = a.launch(app, 0).unwrap();
    let target = Scope {
        application: app,
        instance,
        ..scope(studio, p2)
    };
    let Resolved::Basic { username, .. } = r
        .resolve_project_credential(&a, target, &p2.connections[0], 8)
        .unwrap()
    else {
        panic!("type")
    };
    assert_eq!(username.as_str(), "local");
    // A removal followed by a later re-add must not silently restore the old
    // credentials, including those in an account other than the updating account.
    for index in [2, 3] {
        let review = r.review(&a, &versions[index].1).unwrap();
        r.install(&mut a, &versions[index].1, &review, 0).unwrap();
    }
    let p4 = &versions[3].0;
    for account_scope in [false, true] {
        if account_scope {
            r.bind_account(&mut a, account(), 0).unwrap();
        } else {
            r.sign_out(&mut a, 0).unwrap();
        }
        let instance = a.launch(app, 0).unwrap();
        let target = Scope {
            application: app,
            instance,
            ..scope(studio, p4)
        };
        assert!(matches!(
            r.resolve_project_credential(&a, target, &p4.connections[0], 8),
            Err(AppError::NotFound)
        ));
        for (n, connection) in p4.connections.iter().enumerate() {
            let grant = r
                .prepare_project_credential(&a, instance, p4, connection.id, 8, 20 + n as u64)
                .unwrap();
            r.save_project_credential(&a, &grant, p4, 8, b"fixture", b"filled-slot")
                .unwrap();
        }
    }
    // Replacing the signed ProjectId cannot strand 32 unreachable slots in either
    // namespace. Every old slot is pruned in the package installation transaction.
    let review = r.review(&a, &versions[4].1).unwrap();
    r.install(&mut a, &versions[4].1, &review, 0).unwrap();
    let p5 = &versions[4].0;
    for account_scope in [false, true] {
        if account_scope {
            r.bind_account(&mut a, account(), 0).unwrap();
        } else {
            r.sign_out(&mut a, 0).unwrap();
        }
        let instance = a.launch(app, 0).unwrap();
        let grant = r
            .prepare_project_credential(&a, instance, p5, Id(4), 8, 100)
            .unwrap();
        assert_eq!(grant.request().stored_revision, 0);
        r.save_project_credential(&a, &grant, p5, 8, b"new-project", b"new-access")
            .unwrap();
    }
}
#[test]
fn update_flush_failure_preserves_package_and_all_scope_credentials_together() {
    let (mut r, mut a, studio, p1) = provision();
    let package1 = r.build_project(p1.id, 1, &elf::valid()).unwrap();
    let mut p2 = p1.clone();
    p2.revision = 2;
    p2.version = 2;
    p2.connections.clear();
    r.save_project(&p2, Some(1)).unwrap();
    let package2 = r.build_project(p2.id, 2, &elf::valid()).unwrap();
    let review = r.review(&a, &package1).unwrap();
    r.approve_publisher(
        &a,
        gen_runtime::Publisher {
            fingerprint: review.publisher,
            label: Text::literal("Fault fixture author"),
        },
    )
    .unwrap();
    let review = r.review(&a, &package1).unwrap();
    let id = r.install(&mut a, &package1, &review, 0).unwrap();
    for account_scope in [false, true] {
        if account_scope {
            r.bind_account(
                &mut a,
                gen_system::account::VerifiedAccount {
                    id: gen_system::account::AccountId([0x66; 32]),
                },
                0,
            )
            .unwrap();
        }
        let instance = a.launch(id, 0).unwrap();
        let auth = r
            .prepare_project_credential(&a, instance, &p1, Id(4), 8, 1)
            .unwrap();
        r.save_project_credential(&a, &auth, &p1, 8, b"old-user", b"still-committed")
            .unwrap();
    }
    let disk = r.into_device();
    let flush = disk.fail_flush.clone();
    let mut r = Runtime::mount(disk).unwrap();
    let mut a = ApplicationManager::new();
    r.unlock(&mut a, &mut PASSWORD.to_vec(), 0).unwrap();
    let review = r.review(&a, &package2).unwrap();
    flush.set(true);
    assert_eq!(
        r.install(&mut a, &package2, &review, 0),
        Err(AppError::Storage)
    );
    assert!(!r.unlocked());
    flush.set(false);
    // The injected failure occurs after every replacement/prune record is written,
    // at the first directory barrier. None may become visible after a remount.
    let mut r = Runtime::mount(r.into_device()).unwrap();
    let mut a = ApplicationManager::new();
    r.unlock(&mut a, &mut PASSWORD.to_vec(), 0).unwrap();
    assert_eq!(a.get(id).unwrap().manifest.version, 1);
    for account_scope in [false, true] {
        if account_scope {
            r.bind_account(
                &mut a,
                gen_system::account::VerifiedAccount {
                    id: gen_system::account::AccountId([0x66; 32]),
                },
                0,
            )
            .unwrap();
        } else {
            r.sign_out(&mut a, 0).unwrap();
        }
        let instance = a.launch(id, 0).unwrap();
        let target = Scope {
            application: id,
            instance,
            ..scope(studio, &p1)
        };
        let Resolved::Basic {
            username, password, ..
        } = r
            .resolve_project_credential(&a, target, &p1.connections[0], 8)
            .unwrap()
        else {
            panic!("type")
        };
        assert_eq!(username.as_str(), "old-user");
        assert_eq!(password.as_str(), "still-committed");
    }
    let review = r.review(&a, &package2).unwrap();
    r.install(&mut a, &package2, &review, 0).unwrap();
    assert_eq!(a.get(id).unwrap().manifest.version, 2);
}
