use gen_app_contract::{AppError, Text, authoring::publication::*, key_portfolio::Algorithm};
use gen_apps::ApplicationManager;
use gen_crypto::{PortableEnvelope, Vault};
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::Runtime;
use gen_system::account::{AccountId, VerifiedAccount};
struct Disk(Vec<[u8; SECTOR_SIZE]>);
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_sector(&mut self, n: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *out = *self.0.get(n as usize).ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, n: u64, data: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *self.0.get_mut(n as usize).ok_or(DeviceError::Bounds)? = *data;
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }
}
#[test]
fn publisher_signing_uses_existing_account_material_context_and_expiry_and_stops_when_locked() {
    let mut runtime = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    let mut apps = ApplicationManager::new();
    runtime
        .provision(&mut apps, &mut b"publisher profile password".to_vec(), 0)
        .unwrap();
    runtime
        .bind_account(
            &mut apps,
            VerifiedAccount {
                id: AccountId([1; 32]),
            },
            0,
        )
        .unwrap();
    assert!(runtime.publisher_public_key([3; 32], 1).is_err());
    let identity = runtime.cloud_identity().unwrap();
    let encoded = runtime
        .create_portable_portfolio_key([3; 32], 1, Algorithm::MlDsa65)
        .unwrap();
    let envelope = PortableEnvelope::decode(&encoded).unwrap();
    runtime
        .import_portable_portfolio_key(&envelope, &identity.public_key)
        .unwrap();
    let public = runtime.publisher_public_key([3; 32], 1).unwrap();
    assert_eq!(gen_crypto::digest(&public), envelope.descriptor.fingerprint);
    let fields = PublisherProofFields {
        account: [1; 32],
        device: identity.device,
        key_id: [3; 32],
        key_version: 1,
        publisher: gen_crypto::digest(&public),
        operation: [5; 32],
        challenge: [6; 32],
        nonce: [7; 32],
        audience: Text::literal("https://store.ogen.test"),
        label: Text::literal("Publisher"),
        expires: 1120,
    };
    let proof = PublisherProof::new(fields).unwrap();
    let signature = runtime.sign_publisher_proof(&proof, 1000).unwrap();
    let mut message = [0; PUBLISHER_PROOF_BYTES];
    let n = proof.encode(&mut message, 1000).unwrap();
    assert!(
        Vault::verify(
            &public,
            &message[..n],
            b"ogen.store.publisher.proof.v1",
            &signature
        )
        .unwrap()
    );
    assert!(
        !Vault::verify(
            &public,
            &message[..n],
            gen_crypto::PACKAGE_SIGNING_CONTEXT,
            &signature
        )
        .unwrap()
    );
    let wrong = PublisherProof::new(PublisherProofFields {
        account: [8; 32],
        ..fields
    })
    .unwrap();
    assert_eq!(
        runtime.sign_publisher_proof(&wrong, 1000),
        Err(AppError::Authentication)
    );
    assert_eq!(
        runtime.sign_publisher_proof(&proof, 1120),
        Err(AppError::StaleInstance)
    );
    runtime.lock(&mut apps, 1).unwrap();
    assert_eq!(
        runtime.sign_publisher_proof(&proof, 1000),
        Err(AppError::Locked)
    );
}
