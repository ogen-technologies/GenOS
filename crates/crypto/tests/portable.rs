use gen_app_contract::{
    AppError,
    key_portfolio::{Algorithm, AuditPin},
};
use gen_crypto::{
    LocalVault, PortableDescriptor, PortableEnvelope, RECOVERY_PROOF_CONTEXT, RecipientPublic,
    RecoveryAccess, RecoveryKit, RecoverySecret, TransferPolicy, Vault, digest,
};

fn descriptor(algorithm: Algorithm) -> PortableDescriptor {
    PortableDescriptor {
        account: [7; 32],
        key: [9; 32],
        material_version: 1,
        algorithm,
        fingerprint: [1; 32],
    }
}

#[test]
fn portable_material_rewrap_recovery_and_independent_profile_roundtrip() {
    let (mut first, _, _) =
        LocalVault::create(&mut b"portable source test password".to_vec()).unwrap();
    let signing = first.create_cloud_signing_key().unwrap();
    let signer = first.cloud_signing_public(&signing).unwrap();
    let receiver = first.create_cloud_receiver().unwrap();
    let id = digest(&signer);
    let (secret, kit) = first
        .create_recovery_kit(
            [7; 32],
            "https://cloud.ogen.test",
            1,
            AuditPin::default(),
            &signing,
        )
        .unwrap();
    let code = secret.display_code();
    let encoded = kit.encode().unwrap();
    assert!(encoded.len() <= 16384);
    assert!(
        !encoded
            .windows(code.len())
            .any(|window| window == &code[..])
    );
    let kit = RecoveryKit::decode(&encoded).unwrap();
    kit.verify(digest(&signer), "https://cloud.ogen.test")
        .unwrap();
    assert!(kit.verify([3; 32], "https://cloud.ogen.test").is_err());
    assert!(kit.verify(digest(&signer), "https://other.test").is_err());
    for cut in [0, 8, 100, encoded.len() - 1] {
        assert!(RecoveryKit::decode(&encoded[..cut]).is_err());
    }
    let mut trailing = encoded.clone();
    trailing.push(0);
    assert!(RecoveryKit::decode(&trailing).is_err());
    let mut entered = code.to_vec();
    let parsed = RecoverySecret::parse(&mut entered).unwrap();
    assert!(entered.iter().all(|b| *b == 0));
    let mut recovery =
        RecoveryAccess::open(&kit, &parsed, digest(&signer), "https://cloud.ogen.test").unwrap();
    let challenge = b"OGEN-CLOUD-RECOVERY-2\nhttps://cloud.ogen.test\nfixture challenge";
    let proof = recovery.sign_challenge(challenge).unwrap();
    assert!(
        Vault::verify(
            &kit.authentication_public,
            challenge,
            RECOVERY_PROOF_CONTEXT,
            &proof
        )
        .unwrap()
    );
    assert!(
        recovery
            .sign_challenge(b"OGEN-CLOUD-RECOVERY-2\nhttps://other.test\nchallenge")
            .is_err()
    );
    let (mut destination, _, _) =
        LocalVault::create(&mut b"independent destination password".to_vec()).unwrap();
    let next_signing = destination.create_cloud_signing_key().unwrap();
    let next_signer = destination.cloud_signing_public(&next_signing).unwrap();
    let next_receiver = destination.create_cloud_receiver().unwrap();
    let next_id = digest(&next_signer);
    for algorithm in [Algorithm::MlKem768, Algorithm::MlDsa65, Algorithm::XgenK512] {
        let original = first
            .create_portable_key(
                descriptor(algorithm),
                &signing,
                &[
                    RecipientPublic {
                        id,
                        key_version: 1,
                        public: receiver.public.clone(),
                    },
                    kit.recipient(),
                ],
                TransferPolicy::OWNER_ONLY,
            )
            .unwrap();
        let bytes = original.encode().unwrap();
        let original = PortableEnvelope::decode(&bytes).unwrap();
        original.verify(&signer).unwrap();
        let locally = first
            .import_portable_key(&original, &signer, &receiver.sealed, id, 1)
            .unwrap();
        assert_eq!(locally.fingerprint, original.descriptor.fingerprint);
        assert!(
            destination
                .import_portable_key(&original, &signer, &next_receiver.sealed, next_id, 1)
                .is_err()
        );
        let transferred = recovery
            .transfer(
                &original,
                &signer,
                RecipientPublic {
                    id: next_id,
                    key_version: 1,
                    public: next_receiver.public.clone(),
                },
            )
            .unwrap();
        assert_eq!(transferred.descriptor, original.descriptor);
        assert_eq!(transferred.material, original.material);
        assert_eq!(transferred.envelope_revision, 2);
        assert_eq!(transferred.previous_manifest, original.digest().unwrap());
        let imported = destination
            .import_portable_key(
                &transferred,
                &kit.authentication_public,
                &next_receiver.sealed,
                next_id,
                1,
            )
            .unwrap();
        assert_eq!(imported.fingerprint, original.descriptor.fingerprint);
        destination
            .inspect_portfolio_key(&[7; 32], &[9; 32], 1, algorithm, imported.sealed)
            .unwrap();
        let changed = first
            .rewrap_portable_key(
                &original,
                gen_crypto::RewrapRequest {
                    admitted_signer: &signer,
                    receiver_sealed: &receiver.sealed,
                    recipient: id,
                    receiver_version: 1,
                    signing: &signing,
                    recipients: &[RecipientPublic {
                        id: next_id,
                        key_version: 1,
                        public: next_receiver.public.clone(),
                    }],
                    policy: TransferPolicy::OWNER_ONLY,
                },
            )
            .unwrap();
        assert!(
            first
                .import_portable_key(&changed, &signer, &receiver.sealed, id, 1)
                .is_err()
        );
        destination
            .import_portable_key(&changed, &signer, &next_receiver.sealed, next_id, 1)
            .unwrap();
        let mut corrupted = bytes;
        let last = corrupted.len() - 1;
        corrupted[last] ^= 1;
        let bad = PortableEnvelope::decode(&corrupted).unwrap();
        assert_eq!(bad.verify(&signer), Err(AppError::Authentication));
    }
    let (wrong_secret, _) = first
        .create_recovery_kit(
            [7; 32],
            "https://cloud.ogen.test",
            2,
            AuditPin::default(),
            &signing,
        )
        .unwrap();
    assert!(
        RecoveryAccess::open(
            &kit,
            &wrong_secret,
            digest(&signer),
            "https://cloud.ogen.test"
        )
        .is_err()
    );
}
