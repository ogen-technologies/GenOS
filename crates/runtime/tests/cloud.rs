use gen_app_contract::AppError;
use gen_apps::ApplicationManager;
use gen_crypto::{CLOUD_AUTH_CONTEXT, Vault};
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::Runtime;
struct Disk(Vec<[u8; SECTOR_SIZE]>);
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_sector(&mut self, n: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *out = *self.0.get(n as usize).ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, n: u64, bytes: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *self.0.get_mut(n as usize).ok_or(DeviceError::Bounds)? = *bytes;
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }
}
#[test]
fn profile_cloud_identity_is_durable_context_bound_and_unavailable_after_lock() {
    let mut manager = ApplicationManager::new();
    let mut runtime = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    runtime
        .provision(&mut manager, &mut b"cloud test password".to_vec(), 0)
        .unwrap();
    let first = runtime.cloud_identity().unwrap();
    let message = b"OGEN-CLOUD-AUTH-1\nhttps://cloud.ogen.test\nregister\nfixture";
    let signature = runtime.sign_cloud_authentication(message).unwrap();
    assert!(Vault::verify(&first.public_key, message, CLOUD_AUTH_CONTEXT, &signature).unwrap());
    assert!(
        !Vault::verify(
            &first.public_key,
            message,
            gen_crypto::PACKAGE_SIGNING_CONTEXT,
            &signature
        )
        .unwrap()
    );
    assert_eq!(
        runtime.sign_cloud_authentication(b"arbitrary unsigned package"),
        Err(AppError::Invalid)
    );
    runtime.lock(&mut manager, 1).unwrap();
    assert!(matches!(runtime.cloud_identity(), Err(AppError::Locked)));
    assert_eq!(
        runtime.sign_cloud_authentication(message),
        Err(AppError::Locked)
    );
    let mut runtime = Runtime::mount(runtime.into_device()).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .unlock(&mut manager, &mut b"cloud test password".to_vec(), 0)
        .unwrap();
    let reopened = runtime.cloud_identity().unwrap();
    assert_eq!(first.public_key, reopened.public_key);
    assert_eq!(first.device, reopened.device);
    let other_signature = runtime.sign_cloud_authentication(message).unwrap();
    assert!(
        Vault::verify(
            &first.public_key,
            message,
            CLOUD_AUTH_CONTEXT,
            &other_signature
        )
        .unwrap()
    );
}
#[test]
fn enrollment_ticket_is_durable_profile_scoped_and_never_replaced_during_an_active_attempt() {
    let mut manager = ApplicationManager::new();
    let mut runtime = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    runtime
        .provision(&mut manager, &mut b"pairing profile password".to_vec(), 0)
        .unwrap();
    let first = runtime
        .prepare_cloud_pairing("Mon PC", "owner@ogen-technologies.com", 1000)
        .unwrap();
    let ticket = *first.ticket;
    assert_ne!(ticket, [0; 32]);
    assert_eq!(
        *runtime
            .prepare_cloud_pairing("Mon PC", "owner@ogen-technologies.com", 1001)
            .unwrap()
            .ticket,
        ticket
    );
    assert!(matches!(
        runtime.prepare_cloud_pairing("Autre PC", "owner@ogen-technologies.com", 1001),
        Err(AppError::Busy)
    ));
    runtime.lock(&mut manager, 1).unwrap();
    assert!(matches!(
        runtime.cloud_pairing_attempt(),
        Err(AppError::Locked)
    ));
    let mut runtime = Runtime::mount(runtime.into_device()).unwrap();
    runtime
        .unlock(
            &mut ApplicationManager::new(),
            &mut b"pairing profile password".to_vec(),
            0,
        )
        .unwrap();
    let saved = runtime.cloud_pairing_attempt().unwrap().unwrap();
    assert_eq!(*saved.ticket, ticket);
    assert_eq!(saved.address.as_str(), "owner@ogen-technologies.com");
    let replaced = runtime
        .prepare_cloud_pairing("Mon PC", "owner@ogen-technologies.com", 1600)
        .unwrap();
    assert_ne!(*replaced.ticket, ticket);
    runtime.clear_cloud_pairing().unwrap();
    assert!(runtime.cloud_pairing_attempt().unwrap().is_none());
}
#[test]
fn approved_profile_import_preserves_material_and_account_signer_anchors_survive_remount() {
    use gen_app_contract::key_portfolio::Algorithm;
    use gen_crypto::RecipientPublic;
    use gen_system::account::{AccountId, VerifiedAccount};
    let mut apps = ApplicationManager::new();
    let mut owner = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    owner
        .provision(&mut apps, &mut b"owner share profile".to_vec(), 0)
        .unwrap();
    owner
        .bind_account(
            &mut apps,
            VerifiedAccount {
                id: AccountId([9; 32]),
            },
            0,
        )
        .unwrap();
    let public = owner.cloud_identity().unwrap().public_key;
    let original = gen_crypto::PortableEnvelope::decode(
        &owner
            .create_portable_portfolio_key([3; 32], 1, Algorithm::MlDsa65)
            .unwrap(),
    )
    .unwrap();
    let expected = original.descriptor.fingerprint;
    let mut target = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    target
        .provision(
            &mut ApplicationManager::new(),
            &mut b"target share profile".to_vec(),
            0,
        )
        .unwrap();
    let identity = target.cloud_identity().unwrap();
    let receiver = target.cloud_receiver().unwrap();
    target
        .bind_account(
            &mut ApplicationManager::new(),
            VerifiedAccount {
                id: AccountId([9; 32]),
            },
            0,
        )
        .unwrap();
    assert!(!target.cloud_signer_known(&public).unwrap());
    target.retain_cloud_signer(&public).unwrap();
    assert!(target.cloud_signer_known(&public).unwrap());
    assert!(
        target
            .import_portable_portfolio_key(&original, &public)
            .is_err(),
        "metadata/admission alone cannot unwrap material"
    );
    let own = owner.cloud_identity().unwrap();
    let receiving = owner.cloud_receiver().unwrap();
    let next = owner
        .rewrap_portable_portfolio_key(
            &original,
            &public,
            &[
                RecipientPublic {
                    id: own.device,
                    key_version: 1,
                    public: receiving.public,
                },
                RecipientPublic {
                    id: identity.device,
                    key_version: 1,
                    public: receiver.public,
                },
            ],
        )
        .unwrap();
    assert_eq!(next.descriptor.fingerprint, expected);
    assert_eq!(
        target
            .import_portable_portfolio_key(&next, &public)
            .unwrap(),
        expected
    );
    let mut target = Runtime::mount(target.into_device()).unwrap();
    target
        .unlock(
            &mut ApplicationManager::new(),
            &mut b"target share profile".to_vec(),
            0,
        )
        .unwrap();
    assert!(target.cloud_signer_known(&public).unwrap());
    assert_eq!(
        target
            .verify_portable_portfolio_key([3; 32], 1, Algorithm::MlDsa65)
            .unwrap(),
        expected
    );
    target
        .bind_account(
            &mut ApplicationManager::new(),
            VerifiedAccount {
                id: AccountId([8; 32]),
            },
            0,
        )
        .unwrap();
    assert!(
        !target.cloud_signer_known(&public).unwrap(),
        "anchors never cross an account scope"
    );
}

#[test]
fn portfolio_material_and_audit_pin_are_account_bound_persisted_and_never_overwritten_on_retry() {
    use gen_app_contract::key_portfolio::{Algorithm, AuditPin};
    use gen_system::account::{AccountId, VerifiedAccount};
    let mut manager = ApplicationManager::new();
    let mut runtime = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    runtime
        .provision(&mut manager, &mut b"portfolio test password".to_vec(), 0)
        .unwrap();
    assert!(matches!(
        runtime.create_portfolio_key([1; 32], 1, Algorithm::MlDsa65),
        Err(AppError::AccountRequired)
    ));
    runtime
        .bind_account(
            &mut manager,
            VerifiedAccount {
                id: AccountId([7; 32]),
            },
            0,
        )
        .unwrap();
    assert_eq!(runtime.cloud_audit_pin().unwrap(), AuditPin::default());
    for algorithm in [Algorithm::MlDsa65, Algorithm::MlKem768, Algorithm::XgenK512] {
        let id = match algorithm {
            Algorithm::MlDsa65 => [1; 32],
            Algorithm::MlKem768 => [2; 32],
            Algorithm::XgenK512 => [3; 32],
        };
        let key = runtime.create_portfolio_key(id, 1, algorithm).unwrap();
        assert!(key.sealed.starts_with(b"GCSL"));
        let repeated = runtime.create_portfolio_key(id, 1, algorithm).unwrap();
        assert_eq!(key.fingerprint, repeated.fingerprint);
        assert_eq!(key.sealed, repeated.sealed);
        let next = runtime.create_portfolio_key(id, 2, algorithm).unwrap();
        assert_ne!(key.fingerprint, next.fingerprint);
    }
    let pin = AuditPin {
        sequence: 1,
        revision: 1,
        hash: [9; 32],
    };
    runtime.save_cloud_audit_pin(pin).unwrap();
    assert_eq!(
        runtime.save_cloud_audit_pin(AuditPin {
            hash: [8; 32],
            ..pin
        }),
        Err(AppError::StaleInstance)
    );
    runtime.lock(&mut manager, 1).unwrap();
    assert!(runtime.cloud_audit_pin().is_err());
    let mut runtime = Runtime::mount(runtime.into_device()).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .unlock(&mut manager, &mut b"portfolio test password".to_vec(), 0)
        .unwrap();
    runtime
        .bind_account(
            &mut manager,
            VerifiedAccount {
                id: AccountId([7; 32]),
            },
            0,
        )
        .unwrap();
    assert_eq!(runtime.cloud_audit_pin().unwrap(), pin);
    runtime
        .bind_account(
            &mut manager,
            VerifiedAccount {
                id: AccountId([6; 32]),
            },
            0,
        )
        .unwrap();
    assert_eq!(runtime.cloud_audit_pin().unwrap(), AuditPin::default());
    let other = runtime
        .create_portfolio_key([1; 32], 1, Algorithm::MlDsa65)
        .unwrap();
    assert!(other.sealed.starts_with(b"GCSL"));
}

#[test]
fn unresolved_mutation_survives_lock_remount_and_exact_confirmation_requires_audit() {
    use gen_app_contract::key_portfolio::AuditPin;
    use gen_system::account::{AccountId, VerifiedAccount};
    let mut manager = ApplicationManager::new();
    let mut runtime = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    runtime
        .provision(&mut manager, &mut b"journal source password".to_vec(), 0)
        .unwrap();
    runtime
        .bind_account(
            &mut manager,
            VerifiedAccount {
                id: AccountId([7; 32]),
            },
            0,
        )
        .unwrap();
    let body = b"{\"operationId\":\"fixture\"}";
    runtime
        .prepare_cloud_mutation([1; 32], 0, "/wallet/revoke", body)
        .unwrap();
    assert_eq!(
        runtime.prepare_cloud_mutation([2; 32], 0, "/wallet/revoke", body),
        Err(AppError::Busy)
    );
    runtime.lock(&mut manager, 1).unwrap();
    assert!(runtime.cloud_pending_mutation().is_err());
    let mut reopened = Runtime::mount(runtime.into_device()).unwrap();
    reopened
        .unlock(
            &mut ApplicationManager::new(),
            &mut b"journal source password".to_vec(),
            0,
        )
        .unwrap();
    let pending = reopened.cloud_pending_mutation().unwrap().unwrap();
    assert_eq!(pending.operation, [1; 32]);
    assert_eq!(&*pending.body, body);
    assert_eq!(pending.body_digest, gen_crypto::digest(body));
    assert_eq!(
        reopened.confirm_cloud_mutation([1; 32], pending.body_digest, 1),
        Err(AppError::StaleInstance)
    );
    reopened
        .save_cloud_audit_pin(AuditPin {
            sequence: 1,
            revision: 1,
            hash: [9; 32],
        })
        .unwrap();
    reopened
        .confirm_cloud_mutation([1; 32], pending.body_digest, 1)
        .unwrap();
    assert!(reopened.cloud_pending_mutation().unwrap().is_none());
}

#[test]
fn verified_recovery_requires_independent_import_and_restores_without_cloud_authentication() {
    use gen_system::account::{AccountId, Session, VerifiedAccount};
    let mut manager = ApplicationManager::new();
    let mut runtime = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    runtime
        .provision(
            &mut manager,
            &mut b"kit source profile password".to_vec(),
            0,
        )
        .unwrap();
    runtime
        .bind_account(
            &mut manager,
            VerifiedAccount {
                id: AccountId([7; 32]),
            },
            0,
        )
        .unwrap();
    runtime.cloud_identity().unwrap();
    let secret = runtime
        .prepare_cloud_recovery("https://cloud.ogen.test")
        .unwrap();
    let kit = runtime.export_cloud_recovery_kit().unwrap();
    let status = runtime.cloud_recovery_status().unwrap().unwrap();
    assert!(!status.verified);
    assert!(runtime.cloud_recovery_publication().unwrap().is_none());
    let parsed = gen_crypto::RecoveryKit::decode(&kit).unwrap();
    let access = gen_crypto::RecoveryAccess::open(
        &parsed,
        &secret,
        status.owner_anchor,
        "https://cloud.ogen.test",
    )
    .unwrap();
    assert!(
        runtime
            .confirm_recovery_verification(status.kit_digest, &[0; 3309])
            .is_err()
    );
    let mut destination = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    destination
        .provision(
            &mut ApplicationManager::new(),
            &mut b"fresh recovery destination".to_vec(),
            0,
        )
        .unwrap();
    let expected = destination
        .import_recovery_canary(
            &kit,
            &secret,
            status.owner_anchor,
            "https://cloud.ogen.test",
        )
        .unwrap();
    drop(secret);
    let mut destination = Runtime::mount(destination.into_device()).unwrap();
    destination
        .unlock(
            &mut ApplicationManager::new(),
            &mut b"fresh recovery destination".to_vec(),
            0,
        )
        .unwrap();
    assert_eq!(
        destination.verify_imported_recovery_canary().unwrap(),
        expected
    );
    assert_eq!(destination.session(), Session::Guest);
    let signature = access
        .sign_challenge(&runtime.recovery_verification_challenge().unwrap())
        .unwrap();
    runtime
        .confirm_recovery_verification(status.kit_digest, &signature)
        .unwrap();
    assert!(runtime.cloud_recovery_status().unwrap().unwrap().verified);
    let publication = runtime.cloud_recovery_publication().unwrap().unwrap();
    assert_eq!(publication.kit, kit);
    runtime.lock(&mut manager, 1).unwrap();
    let mut reopened = Runtime::mount(runtime.into_device()).unwrap();
    reopened
        .unlock(
            &mut ApplicationManager::new(),
            &mut b"kit source profile password".to_vec(),
            0,
        )
        .unwrap();
    assert!(reopened.cloud_recovery_status().unwrap().unwrap().verified);
    assert!(reopened.cloud_recovery_publication().unwrap().is_some());
    reopened
        .mark_cloud_recovery_published(status.kit_digest)
        .unwrap();
    assert!(reopened.cloud_recovery_publication().unwrap().is_none());
}

#[test]
fn abandoning_failed_unverified_export_never_removes_existing_keys_or_a_used_recovery_recipient() {
    use gen_app_contract::key_portfolio::Algorithm;
    use gen_crypto::PortableEnvelope;
    use gen_system::account::{AccountId, VerifiedAccount};
    let mut manager = ApplicationManager::new();
    let mut runtime = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    runtime
        .provision(&mut manager, &mut b"abandon fixture password".to_vec(), 0)
        .unwrap();
    runtime.cloud_identity().unwrap();
    runtime
        .bind_account(
            &mut manager,
            VerifiedAccount {
                id: AccountId([7; 32]),
            },
            0,
        )
        .unwrap();
    let first = runtime
        .create_portfolio_key([8; 32], 1, Algorithm::XgenK512)
        .unwrap()
        .fingerprint;
    let _secret = runtime
        .prepare_cloud_recovery("https://cloud.ogen.test")
        .unwrap();
    let status = runtime.cloud_recovery_status().unwrap().unwrap();
    let portable = PortableEnvelope::decode(
        &runtime
            .create_portable_portfolio_key([9; 32], 1, Algorithm::MlKem768)
            .unwrap(),
    )
    .unwrap();
    assert!(
        !portable.policy.recovery,
        "an unverified ceremony cannot be a wallet recovery recipient"
    );
    assert_eq!(portable.recipients.len(), 1);
    assert_eq!(
        runtime.abandon_unverified_cloud_recovery([5; 32]),
        Err(AppError::Denied)
    );
    runtime
        .abandon_unverified_cloud_recovery(status.kit_digest)
        .unwrap();
    assert!(runtime.cloud_recovery_status().unwrap().is_none());
    assert_eq!(
        runtime
            .create_portfolio_key([8; 32], 1, Algorithm::XgenK512)
            .unwrap()
            .fingerprint,
        first
    );
    let secret = runtime
        .prepare_cloud_recovery("https://cloud.ogen.test")
        .unwrap();
    let status = runtime.cloud_recovery_status().unwrap().unwrap();
    let kit =
        gen_crypto::RecoveryKit::decode(&runtime.export_cloud_recovery_kit().unwrap()).unwrap();
    let access =
        gen_crypto::RecoveryAccess::open(&kit, &secret, status.owner_anchor, &kit.origin).unwrap();
    let signature = access
        .sign_challenge(&runtime.recovery_verification_challenge().unwrap())
        .unwrap();
    runtime
        .confirm_recovery_verification(status.kit_digest, &signature)
        .unwrap();
    let used = PortableEnvelope::decode(
        &runtime
            .create_portable_portfolio_key([10; 32], 1, Algorithm::MlDsa65)
            .unwrap(),
    )
    .unwrap();
    assert!(used.policy.recovery);
    assert_eq!(used.recipients.len(), 2);
    assert_eq!(
        runtime.abandon_unverified_cloud_recovery(status.kit_digest),
        Err(AppError::Denied)
    );
    runtime
        .mark_cloud_recovery_published(status.kit_digest)
        .unwrap();
    assert_eq!(
        runtime.abandon_unverified_cloud_recovery(status.kit_digest),
        Err(AppError::Denied)
    );
    runtime
        .mark_cloud_recovery_revoked(status.kit_digest)
        .unwrap();
    let retired = runtime.cloud_recovery_status().unwrap().unwrap();
    assert!(retired.verified && retired.server_disabled);
    let next = PortableEnvelope::decode(
        &runtime
            .create_portable_portfolio_key([11; 32], 1, Algorithm::XgenK512)
            .unwrap(),
    )
    .unwrap();
    assert!(!next.policy.recovery);
    assert_eq!(
        next.recipients.len(),
        1,
        "confirmed retirement cannot silently wrap another key to the old recovery recipient"
    );
    assert_eq!(
        runtime.mark_cloud_recovery_published(status.kit_digest),
        Err(AppError::Denied)
    );
    assert_eq!(
        runtime.confirm_recovery_verification(status.kit_digest, &signature),
        Err(AppError::Denied)
    );
}
