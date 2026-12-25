#[path = "../../package/tests/support/mod.rs"]
mod elf;
use gen_app_contract::*;
use gen_apps::ApplicationManager;
use gen_crypto::{Usage, Vault};
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::{ExecutionTarget, Publisher, Runtime, presentation::Presentations};

struct Disk(Vec<[u8; SECTOR_SIZE]>);
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_sector(&mut self, i: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *out = *self.0.get(i as usize).ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, i: u64, data: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *self.0.get_mut(i as usize).ok_or(DeviceError::Bounds)? = *data;
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }
}
fn target(architecture: ExecutableArchitecture) -> ExecutionTarget {
    ExecutionTarget {
        architecture,
        surface: SURFACE_WINDOWED,
        width: 1280,
        height: 640,
        inputs: INPUT_POINTER | INPUT_KEYBOARD,
    }
}
fn package(architecture: ExecutableArchitecture) -> Vec<u8> {
    let manifest = AppManifest {
        target: Some(ExecutableTarget {
            architecture,
            surfaces: SURFACE_COMPACT | SURFACE_WINDOWED,
            viewport: ViewportConstraints {
                min_width: 480,
                min_height: 320,
                max_width: 1600,
                max_height: 1200,
            },
            required_inputs: INPUT_KEYBOARD,
        }),
        bundle: Text::literal("org.example.target"),
        name: Text::literal("Target"),
        description: Text::EMPTY,
        version: 1,
        abi: 5,
        permissions: Permissions::NONE,
        data_schema: 1,
        icon_color: 0x85cbb5,
        fields: [None; FIELD_CAPACITY],
        integration: None,
    };
    let mut image = elf::valid();
    image[18..20].copy_from_slice(&(architecture as u16).to_le_bytes());
    let mut signer = Vault::default();
    let key = signer.generate(Usage::MlDsa65Private).unwrap();
    gen_package::sign_with_resources(&manifest, &image, &[], &signer, key).unwrap()
}
fn provision(target: ExecutionTarget) -> (Runtime<Disk>, ApplicationManager) {
    let mut runtime = Runtime::format_for(Disk(vec![[0; SECTOR_SIZE]; 8192]), target).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .provision(&mut manager, &mut b"isolated target test".to_vec(), 0)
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
    (runtime, manager)
}

#[test]
fn signed_catalogue_metadata_cannot_change_the_admitted_machine() {
    let x86 = package(ExecutableArchitecture::X86_64);
    let arm = package(ExecutableArchitecture::Aarch64);
    assert!(gen_package::VerifiedPackage::verify(&x86).is_ok());
    let (mut pc, manager) = provision(target(ExecutableArchitecture::X86_64));
    assert!(pc.review(&manager, &x86).is_ok());
    assert_eq!(pc.review(&manager, &arm), Err(AppError::Unsupported));
    let (mut mobile, manager) = provision(ExecutionTarget::LEGACY);
    assert_eq!(mobile.review(&manager, &x86), Err(AppError::Unsupported));
    assert_eq!(
        mobile.review(&manager, &arm),
        Err(AppError::Unsupported),
        "keyboard requirement is real"
    );
}

#[test]
fn desktop_admission_uses_available_capacity_and_preserves_signed_size_limits() {
    let bytes = package(ExecutableArchitecture::X86_64);
    let verified = gen_package::VerifiedPackage::verify(&bytes).unwrap();
    let mut manifest = verified.manifest().clone();
    manifest.target.as_mut().unwrap().viewport = ViewportConstraints {
        min_width: 480,
        min_height: 320,
        max_width: 800,
        max_height: 600,
    };
    let desktop = target(ExecutableArchitecture::X86_64);
    assert!(
        desktop.accepts(&manifest),
        "a small application window fits a larger work area"
    );
    assert!(
        !ExecutionTarget {
            height: 260,
            ..desktop
        }
        .accepts(&manifest),
        "the minimum must fit even with native Back chrome"
    );
    assert!(
        !ExecutionTarget {
            surface: SURFACE_COMPACT,
            ..desktop
        }
        .accepts(&manifest),
        "fullscreen still preserves the signed maximum"
    );
}

#[test]
fn a_valid_foreign_installation_never_loads_on_another_isa() {
    let bytes = package(ExecutableArchitecture::X86_64);
    let (mut pc, mut manager) = provision(target(ExecutableArchitecture::X86_64));
    let review = pc.review(&manager, &bytes).unwrap();
    pc.approve_publisher(
        &manager,
        Publisher {
            fingerprint: review.publisher,
            label: Text::literal("Test"),
        },
    )
    .unwrap();
    let review = pc.review(&manager, &bytes).unwrap();
    let id = pc.install(&mut manager, &bytes, &review, 0).unwrap();
    let instance = manager.launch(id, 0).unwrap();
    assert!(pc.load_for_execution(&manager, instance).is_ok());
    pc.lock(&mut manager, 1).unwrap();
    let mut restored =
        Runtime::mount_for(pc.into_device(), target(ExecutableArchitecture::Aarch64)).unwrap();
    let mut manager = ApplicationManager::new();
    restored
        .unlock(&mut manager, &mut b"isolated target test".to_vec(), 0)
        .unwrap();
    let instance = manager.launch(id, 0).unwrap();
    assert_eq!(
        restored.load_for_execution(&manager, instance),
        Err(AppError::Unsupported)
    );
    assert!(
        restored.unlocked(),
        "foreign apps do not destroy access to the user's vault"
    );
}

#[test]
fn eight_presentations_retain_geometry_independently_of_four_residents() {
    let mut presentations = Presentations::default();
    for i in 0..8 {
        let instance = AppInstanceId {
            subject: Subject::new(i, 1).unwrap(),
            generation: 1,
        };
        let request = (i + 1) as u64;
        presentations.admit(instance, request).unwrap();
        presentations
            .update(
                instance,
                request,
                scene::ViewportMetrics {
                    revision: 1,
                    ..scene::ViewportMetrics::legacy()
                },
            )
            .unwrap();
    }
    for i in 0..8 {
        let instance = AppInstanceId {
            subject: Subject::new(i, 1).unwrap(),
            generation: 1,
        };
        assert_eq!(presentations.request(instance), Some((i + 1) as u64));
        assert_eq!(presentations.viewport(instance).unwrap().width, 480);
    }
    presentations.clear();
    assert_eq!(
        presentations.request(AppInstanceId {
            subject: Subject::Atlas,
            generation: 1
        }),
        None
    );
}

#[test]
fn resize_results_are_fenced_by_instance_request_and_revision() {
    let mut p = Presentations::default();
    let instance = AppInstanceId {
        subject: Subject::Notes,
        generation: 1,
    };
    let v = scene::ViewportMetrics {
        revision: 1,
        ..scene::ViewportMetrics::legacy()
    };
    p.admit(instance, 10).unwrap();
    p.update(instance, 10, v).unwrap();
    p.admit(instance, 11).unwrap();
    assert_eq!(
        p.update(instance, 10, scene::ViewportMetrics { revision: 2, ..v }),
        Err(AppError::StaleInstance)
    );
    p.update(
        instance,
        11,
        scene::ViewportMetrics {
            revision: 2,
            width: 800,
            ..v
        },
    )
    .unwrap();
    assert_eq!(p.update(instance, 11, v), Err(AppError::StaleInstance));
    p.retire(instance);
    let next = AppInstanceId {
        generation: 2,
        ..instance
    };
    p.admit(next, 12).unwrap();
    assert_eq!(
        p.update(instance, 12, scene::ViewportMetrics { revision: 3, ..v }),
        Err(AppError::StaleInstance)
    );
    assert_eq!(p.viewport(next), None);
}
