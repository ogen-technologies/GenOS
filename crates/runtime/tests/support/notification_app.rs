//! Real signed installation shared by notification lifecycle fixtures.
#![allow(dead_code)]
#[path = "../../../package/tests/support/mod.rs"]
mod elf;
use gen_app_contract::{
    AppId, AppManifest, FIELD_CAPACITY, Mode, Permissions, Resource, Rule, Text,
    notifications::application::Command,
};
use gen_apps::ApplicationManager;
use gen_crypto::{Handle, Usage, Vault};
use gen_hal::services::BlockDevice;
use gen_runtime::{Publisher, Runtime, notifications::Center};

pub struct App {
    signer: Vault,
    key: Handle,
    pub id: AppId,
    pub bytes: Vec<u8>,
}
impl App {
    pub fn new() -> Self {
        let mut signer = Vault::default();
        let key = signer.generate(Usage::MlDsa65Private).unwrap();
        let bytes = gen_package::sign(&Self::manifest(1), &elf::valid(), &signer, key).unwrap();
        let id = gen_package::VerifiedPackage::verify(&bytes).unwrap().id();
        Self {
            signer,
            key,
            id,
            bytes,
        }
    }
    fn manifest(version: u64) -> AppManifest {
        AppManifest {
            target: None,
            bundle: Text::literal("org.test.notice"),
            name: Text::literal("Notice"),
            description: Text::literal("Signed notification fixture"),
            version,
            abi: 4,
            permissions: Permissions::NONE.with(Resource::Notifications),
            data_schema: 1,
            icon_color: 0xffffff,
            fields: [None; FIELD_CAPACITY],
            integration: None,
        }
    }
    pub fn package(&self, version: u64) -> Vec<u8> {
        gen_package::sign(
            &Self::manifest(version),
            &elf::valid(),
            &self.signer,
            self.key,
        )
        .unwrap()
    }
    pub fn install<D: BlockDevice>(
        &self,
        runtime: &mut Runtime<D>,
        manager: &mut ApplicationManager,
        bytes: &[u8],
        now: u64,
    ) {
        let review = runtime.review(manager, bytes).unwrap();
        runtime
            .approve_publisher(
                manager,
                Publisher {
                    fingerprint: review.publisher,
                    label: Text::literal("Fixture"),
                },
            )
            .unwrap();
        let review = runtime.review(manager, bytes).unwrap();
        assert_eq!(
            runtime.install(manager, bytes, &review, now).unwrap(),
            self.id
        );
    }
    pub fn allow<D: BlockDevice>(
        &self,
        runtime: &mut Runtime<D>,
        manager: &mut ApplicationManager,
        now: u64,
    ) {
        runtime
            .set_permission(
                manager,
                self.id,
                Resource::Notifications,
                Rule::new(Mode::Always, None),
                now,
            )
            .unwrap();
    }
    pub fn register<D: BlockDevice>(
        &self,
        runtime: &mut Runtime<D>,
        manager: &mut ApplicationManager,
        center: &mut Center,
        now: u64,
    ) {
        let instance = manager.launch(self.id, now).unwrap();
        runtime
            .submit_notification(
                manager,
                instance,
                Command::Register {
                    channel: 1,
                    label: Text::literal("Messages"),
                },
                now,
            )
            .unwrap();
        assert!(runtime.process_notification(manager, center, now).unwrap());
        assert!(runtime.notification_application_current(center, self.id));
    }
}
