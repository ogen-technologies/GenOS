use gen_app_contract::{AppError, AppId, Text};
use gen_apps::ApplicationManager;
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::Runtime;
use gen_studio::{Command, Id, Memory, Project, Value, ValueType, Workspace};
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
fn provision() -> (Runtime<Disk>, ApplicationManager) {
    let mut runtime = Runtime::format(Disk {
        blocks: vec![[0; SECTOR_SIZE]; 32768],
        fail: Rc::new(Cell::new(None)),
    })
    .unwrap();
    let mut apps = ApplicationManager::new();
    runtime
        .provision(&mut apps, &mut b"studio fixture password".to_vec(), 0)
        .unwrap();
    (runtime, apps)
}
fn private_project() -> Project {
    let mut project = Project::new([0x31; 32], "org.test.private-studio", "Projet privé").unwrap();
    project.serial = 4;
    project.memories.push(Memory {
        id: Id(4),
        provider: Id(3),
        name: Text::literal("Contenu privé"),
        kind: ValueType::Text,
        initial: Value::Text("private-studio-content-".repeat(1600)),
        persistent: true,
    });
    project
}
#[test]
fn private_projects_span_records_are_atomic_scoped_and_revision_checked() {
    let (mut runtime, mut apps) = provision();
    let project = private_project();
    let saved = runtime.save_project(&project, None).unwrap();
    assert!(saved.bytes as usize > gen_crypto::MAX_RECORD);
    assert_eq!(runtime.load_project(project.id).unwrap(), project);
    let mut workspace = Workspace::new(project.clone()).unwrap();
    workspace
        .apply(1, &[Command::Rename(Text::literal("Projet suivant"))])
        .unwrap();
    assert_eq!(
        runtime.save_project(workspace.project(), None),
        Err(AppError::StaleInstance)
    );
    let updated = runtime.save_project(workspace.project(), Some(1)).unwrap();
    assert_eq!(updated.revision, 2);
    assert_eq!(runtime.projects().unwrap(), vec![updated]);
    runtime.lock(&mut apps, 1).unwrap();
    assert!(matches!(
        runtime.load_project(project.id),
        Err(AppError::Locked)
    ));
    let disk = runtime.into_device();
    let bytes: Vec<u8> = disk.blocks.iter().flatten().copied().collect();
    for secret in [b"private-studio-content-".as_slice(), b"Projet suivant"] {
        assert!(!bytes.windows(secret.len()).any(|b| b == secret));
    }
    let mut runtime = Runtime::mount(disk).unwrap();
    let mut apps = ApplicationManager::new();
    runtime
        .unlock(&mut apps, &mut b"studio fixture password".to_vec(), 0)
        .unwrap();
    assert_eq!(
        runtime.load_project(project.id).unwrap(),
        *workspace.project()
    );
    assert_eq!(
        runtime.delete_project(project.id, 1),
        Err(AppError::StaleInstance)
    );
    runtime.delete_project(project.id, 2).unwrap();
    assert!(runtime.projects().unwrap().is_empty());
    assert!(matches!(
        runtime.load_project(project.id),
        Err(AppError::NotFound)
    ));
}
#[test]
fn failed_save_preserves_previous_committed_source_and_revokes_private_state() {
    let (mut runtime, mut apps) = provision();
    let project = private_project();
    runtime.save_project(&project, None).unwrap();
    let disk = runtime.into_device();
    let fail = disk.fail.clone();
    let mut runtime = Runtime::mount(disk).unwrap();
    runtime
        .unlock(&mut apps, &mut b"studio fixture password".to_vec(), 0)
        .unwrap();
    let mut workspace = Workspace::new(project.clone()).unwrap();
    workspace
        .apply(
            1,
            &[Command::Rename(Text::literal("Ne doit pas remplacer"))],
        )
        .unwrap();
    fail.set(Some(3));
    assert!(runtime.save_project(workspace.project(), Some(1)).is_err());
    assert!(!runtime.unlocked());
    fail.set(None);
    let mut runtime = Runtime::mount(runtime.into_device()).unwrap();
    let mut apps = ApplicationManager::new();
    runtime
        .unlock(&mut apps, &mut b"studio fixture password".to_vec(), 0)
        .unwrap();
    assert_eq!(runtime.load_project(project.id).unwrap(), project);
}
#[test]
fn optional_studio_admission_preserves_legacy_principals_and_grants_no_rights() {
    let mut apps = ApplicationManager::new();
    let original = apps.len();
    let subject = apps.admit_studio(0).unwrap();
    assert_eq!(apps.len(), original + 1);
    assert_eq!(apps.admit_studio(0), Ok(subject));
    assert_eq!(subject.index(), gen_app_contract::Subject::BUILTIN.len());
    assert_eq!(apps.get(AppId::Studio).unwrap().subject, Some(subject));
    for resource in gen_app_contract::Resource::ALL {
        assert_eq!(
            apps.policy().rule(subject, resource),
            gen_app_contract::Rule::DENY
        );
    }
}
