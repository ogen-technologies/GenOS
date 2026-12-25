#[path = "../../package/tests/support/mod.rs"]
mod elf;
use gen_app_contract::{AppError, AppId, Text};
use gen_apps::ApplicationManager;
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::{Publisher, Runtime};
use gen_studio::{Id, Memory, Project, Value, ValueType};
use std::{cell::Cell, rc::Rc};
#[derive(Clone)]
struct Disk {
    blocks: Vec<[u8; SECTOR_SIZE]>,
    fail: Rc<Cell<Option<usize>>>,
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
        if let Some(n) = self.fail.get() {
            if n == 0 {
                return Err(DeviceError::Failed);
            }
            self.fail.set(Some(n - 1));
        }
        *self.blocks.get_mut(n as usize).ok_or(DeviceError::Bounds)? = *bytes;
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
const PASSWORD: &[u8] = b"project data test fixture";
fn project() -> Project {
    let mut p = Project::new([0x61; 32], "org.test.project-data", "Data fixture").unwrap();
    p.serial = 5;
    p.memories.push(Memory {
        id: Id(4),
        provider: Id(3),
        name: Text::literal("Persistent"),
        kind: ValueType::Text,
        initial: Value::Text(String::new()),
        persistent: true,
    });
    p.memories.push(Memory {
        id: Id(5),
        provider: Id(3),
        name: Text::literal("Volatile"),
        kind: ValueType::Integer,
        initial: Value::Integer(7),
        persistent: false,
    });
    p
}
fn provision() -> (Runtime<Disk>, ApplicationManager) {
    let mut runtime = Runtime::format(Disk {
        blocks: vec![[0; SECTOR_SIZE]; 32768],
        fail: Rc::new(Cell::new(None)),
    })
    .unwrap();
    let mut apps = ApplicationManager::new();
    runtime
        .provision(&mut apps, &mut PASSWORD.to_vec(), 0)
        .unwrap();
    (runtime, apps)
}
fn package(runtime: &mut Runtime<Disk>, p: &Project, expected: Option<u64>) -> Vec<u8> {
    runtime.save_project(p, expected).unwrap();
    runtime
        .build_project(p.id, p.revision, &elf::valid())
        .unwrap()
}
fn install(runtime: &mut Runtime<Disk>, apps: &mut ApplicationManager, package: &[u8]) -> AppId {
    let review = runtime.review(apps, package).unwrap();
    if !review.trusted {
        runtime
            .approve_publisher(
                apps,
                Publisher {
                    fingerprint: review.publisher,
                    label: Text::literal("Test local author"),
                },
            )
            .unwrap();
    }
    let review = runtime.review(apps, package).unwrap();
    runtime.install(apps, package, &review, 0).unwrap()
}
#[test]
fn chunked_project_data_is_scoped_private_durable_and_validated() {
    let (mut runtime, mut apps) = provision();
    let p = project();
    let bytes = package(&mut runtime, &p, None);
    let id = install(&mut runtime, &mut apps, &bytes);
    assert!(
        runtime
            .read_project_values(&apps, id, &p)
            .unwrap()
            .is_empty()
    );
    let values = vec![(Id(4), Value::Text("private-project-data-".repeat(1800)))];
    runtime
        .write_project_values(&apps, id, &p, &values)
        .unwrap();
    assert_eq!(runtime.read_project_values(&apps, id, &p).unwrap(), values);
    assert_eq!(
        runtime.write_project_values(&apps, id, &p, &[(Id(5), Value::Integer(9))]),
        Err(AppError::Invalid)
    );
    assert_eq!(
        runtime.write_project_values(&apps, id, &p, &[(Id(4), Value::Integer(9))]),
        Err(AppError::Invalid)
    );
    let disk = runtime.into_device();
    let raw: Vec<_> = disk.blocks.iter().flatten().copied().collect();
    assert!(!raw.windows(21).any(|b| b == b"private-project-data-"));
    let mut runtime = Runtime::mount(disk).unwrap();
    let mut apps = ApplicationManager::new();
    runtime
        .unlock(&mut apps, &mut PASSWORD.to_vec(), 0)
        .unwrap();
    assert_eq!(runtime.read_project_values(&apps, id, &p).unwrap(), values);
    runtime
        .bind_account(
            &mut apps,
            gen_system::account::VerifiedAccount {
                id: gen_system::account::AccountId([0x79; 32]),
            },
            0,
        )
        .unwrap();
    assert!(
        runtime
            .read_project_values(&apps, id, &p)
            .unwrap()
            .is_empty()
    );
    runtime.sign_out(&mut apps, 0).unwrap();
    assert_eq!(runtime.read_project_values(&apps, id, &p).unwrap(), values);
}
#[test]
fn removal_reinstall_upgrade_and_explicit_erase_preserve_the_real_key() {
    let (mut runtime, mut apps) = provision();
    let mut p = project();
    let bytes = package(&mut runtime, &p, None);
    let id = install(&mut runtime, &mut apps, &bytes);
    let values = vec![(Id(4), Value::Text("retained private value".into()))];
    runtime
        .write_project_values(&apps, id, &p, &values)
        .unwrap();
    runtime.uninstall(&mut apps, id, 0).unwrap();
    assert!(apps.get(id).is_none());
    assert_eq!(runtime.retained_projects().unwrap().len(), 1);
    assert!(runtime.read_project_values(&apps, id, &p).is_err());
    let disk = runtime.into_device();
    let mut runtime = Runtime::mount(disk).unwrap();
    let mut apps = ApplicationManager::new();
    runtime
        .unlock(&mut apps, &mut PASSWORD.to_vec(), 0)
        .unwrap();
    let review = runtime.review(&apps, &bytes).unwrap();
    assert_eq!(review.previous_version, Some(1));
    runtime.install(&mut apps, &bytes, &review, 0).unwrap();
    assert!(runtime.retained_projects().unwrap().is_empty());
    assert_eq!(runtime.read_project_values(&apps, id, &p).unwrap(), values);
    p.version = 2;
    p.revision = 2;
    let update = package(&mut runtime, &p, Some(1));
    install(&mut runtime, &mut apps, &update);
    assert_eq!(runtime.read_project_values(&apps, id, &p).unwrap(), values);
    runtime.uninstall_project(&mut apps, id, true, 0).unwrap();
    install(&mut runtime, &mut apps, &update);
    assert!(
        runtime
            .read_project_values(&apps, id, &p)
            .unwrap()
            .is_empty()
    );
    runtime
        .write_project_values(&apps, id, &p, &values)
        .unwrap();
    runtime.uninstall(&mut apps, id, 0).unwrap();
    runtime.erase_retained_project_data(id).unwrap();
    assert!(runtime.retained_projects().unwrap().is_empty());
    install(&mut runtime, &mut apps, &update);
    assert!(
        runtime
            .read_project_values(&apps, id, &p)
            .unwrap()
            .is_empty()
    );
}
#[test]
fn failed_chunk_commit_keeps_the_previous_snapshot_and_closes_the_vault() {
    let (mut runtime, mut apps) = provision();
    let p = project();
    let bytes = package(&mut runtime, &p, None);
    let id = install(&mut runtime, &mut apps, &bytes);
    let before = vec![(Id(4), Value::Text("committed value".into()))];
    runtime
        .write_project_values(&apps, id, &p, &before)
        .unwrap();
    let disk = runtime.into_device();
    let fail = disk.fail.clone();
    let mut runtime = Runtime::mount(disk).unwrap();
    runtime
        .unlock(&mut apps, &mut PASSWORD.to_vec(), 0)
        .unwrap();
    fail.set(Some(3));
    assert!(
        runtime
            .write_project_values(
                &apps,
                id,
                &p,
                &[(Id(4), Value::Text("uncommitted private value".repeat(1500)))]
            )
            .is_err()
    );
    assert!(!runtime.unlocked());
    fail.set(None);
    let mut runtime = Runtime::mount(runtime.into_device()).unwrap();
    let mut apps = ApplicationManager::new();
    runtime
        .unlock(&mut apps, &mut PASSWORD.to_vec(), 0)
        .unwrap();
    assert_eq!(runtime.read_project_values(&apps, id, &p).unwrap(), before);
}

#[test]
fn retained_review_rejects_schema_change_same_version_replacement_and_lost_consent() {
    use gen_crypto::{Usage, Vault};
    let (mut runtime, mut apps) = provision();
    let mut p = project();
    let temporary = package(&mut runtime, &p, None);
    let manifest = gen_package::VerifiedPackage::verify(&temporary)
        .unwrap()
        .manifest()
        .clone();
    let mut signer = Vault::default();
    let key = signer.generate(Usage::MlDsa65Private).unwrap();
    let signed = |p: &Project, schema: u32| {
        let mut m = manifest.clone();
        m.version = p.version;
        m.name = p.name;
        m.data_schema = schema;
        gen_package::sign_with_program(
            &m,
            &elf::valid(),
            &gen_studio::compile::Program::compile(p.clone())
                .unwrap()
                .encode()
                .unwrap(),
            &signer,
            key,
        )
        .unwrap()
    };
    let first = signed(&p, 1);
    let id = install(&mut runtime, &mut apps, &first);
    runtime
        .write_project_values(&apps, id, &p, &[(Id(4), Value::Text("retained".into()))])
        .unwrap();
    runtime.uninstall(&mut apps, id, 0).unwrap();
    p.name = Text::literal("Different artifact");
    p.revision = 2;
    assert!(matches!(
        runtime.review(&apps, &signed(&p, 1)),
        Err(AppError::Downgrade)
    ));
    p.version = 2;
    assert!(matches!(
        runtime.review(&apps, &signed(&p, 2)),
        Err(AppError::Unsupported)
    ));
    let approved = runtime.review(&apps, &first).unwrap();
    runtime.erase_retained_project_data(id).unwrap();
    assert_eq!(
        runtime.install(&mut apps, &first, &approved, 0),
        Err(AppError::StaleInstance)
    );
    let fresh = runtime.review(&apps, &first).unwrap();
    assert_eq!(fresh.previous_version, None);
    runtime.install(&mut apps, &first, &fresh, 0).unwrap();
}
#[test]
fn corrupt_retention_metadata_never_generates_a_replacement_key_or_removes_data() {
    let (mut runtime, mut apps) = provision();
    let p = project();
    let bytes = package(&mut runtime, &p, None);
    let id = install(&mut runtime, &mut apps, &bytes);
    runtime
        .write_project_values(
            &apps,
            id,
            &p,
            &[(Id(4), Value::Text("not overwritten".into()))],
        )
        .unwrap();
    runtime.uninstall(&mut apps, id, 0).unwrap();
    let mut store = gen_storage::ObjectStore::mount(runtime.into_device()).unwrap();
    let mut tx = store.begin(2048).unwrap();
    tx.put(
        gen_storage::ObjectId(gen_crypto::digest(b"ogen.project.retained.v1")),
        b"invalid retention ciphertext",
    )
    .unwrap();
    tx.commit().unwrap();
    let mut runtime = Runtime::mount(store.into_device()).unwrap();
    let mut apps = ApplicationManager::new();
    runtime
        .unlock(&mut apps, &mut PASSWORD.to_vec(), 0)
        .unwrap();
    assert!(runtime.review(&apps, &bytes).is_err());
    assert!(!runtime.unlocked());
    assert!(apps.get(id).is_none());
}

#[test]
fn interrupted_reinstallation_preserves_retained_key_and_data_for_exact_retry() {
    let (mut runtime, mut apps) = provision();
    let p = project();
    let bytes = package(&mut runtime, &p, None);
    let id = install(&mut runtime, &mut apps, &bytes);
    let saved = vec![(Id(4), Value::Text("retry retained data".into()))];
    runtime.write_project_values(&apps, id, &p, &saved).unwrap();
    runtime.uninstall(&mut apps, id, 0).unwrap();
    let disk = runtime.into_device();
    let fail = disk.fail.clone();
    let mut runtime = Runtime::mount(disk).unwrap();
    runtime
        .unlock(&mut apps, &mut PASSWORD.to_vec(), 0)
        .unwrap();
    let approved = runtime.review(&apps, &bytes).unwrap();
    fail.set(Some(2));
    assert!(runtime.install(&mut apps, &bytes, &approved, 0).is_err());
    assert!(!runtime.unlocked());
    fail.set(None);
    let mut runtime = Runtime::mount(runtime.into_device()).unwrap();
    let mut apps = ApplicationManager::new();
    runtime
        .unlock(&mut apps, &mut PASSWORD.to_vec(), 0)
        .unwrap();
    assert_eq!(runtime.retained_projects().unwrap().len(), 1);
    let approved = runtime.review(&apps, &bytes).unwrap();
    runtime.install(&mut apps, &bytes, &approved, 0).unwrap();
    assert_eq!(runtime.read_project_values(&apps, id, &p).unwrap(), saved);
}
