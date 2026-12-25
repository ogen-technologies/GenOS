use gen_app_contract::AppError;
use gen_crypto::{BOOT_HEADER_BYTES, CRYPTO_SUITE, LocalVault, MAX_RECORD, VaultHeader};
#[test]
fn old_and_unknown_profiles_are_refused_before_authentication() {
    for version in [1, 2] {
        let mut bytes = vec![0; BOOT_HEADER_BYTES + if version == 2 { 16 } else { 0 }];
        bytes[..8].copy_from_slice(b"OGKV\x01\0\0\0");
        bytes[4] = version;
        assert!(matches!(
            VaultHeader::decode(&bytes),
            Err(AppError::Unsupported)
        ));
    }
    let mut bytes = vec![0; BOOT_HEADER_BYTES + 16];
    bytes[..8].copy_from_slice(b"OGKV\x03\0\0\0");
    bytes[BOOT_HEADER_BYTES + 1..BOOT_HEADER_BYTES + 3].copy_from_slice(&0x0305_u16.to_be_bytes());
    assert!(matches!(
        VaultHeader::decode(&bytes),
        Err(AppError::Unsupported)
    ));
}
#[test]
fn covered_maximum_record_roundtrips_with_profile_and_context_binding() {
    let (v, h, _) = LocalVault::create(&mut b"profile-v7-test-secret".to_vec()).unwrap();
    assert_eq!(CRYPTO_SUITE, 0x0309);
    assert_eq!(&h.encode()[..8], b"OGKV\x03\0\0\0");
    assert!(h.requires_system_settings());
    let clear = vec![0x69; MAX_RECORD];
    let id = [3; 32];
    let encrypted = v.encrypt_record(None, &id, 1, &clear).unwrap();
    assert_eq!(encrypted.len(), 17696);
    assert_eq!(encrypted.len(), v.record_ciphertext_limit().unwrap());
    assert_eq!(
        &*v.decrypt_record(None, &id, 1, &encrypted).unwrap(),
        &clear
    );
    assert!(v.decrypt_record(None, &id, 2, &encrypted).is_err());
    assert!(
        v.decrypt_record(None, &id, 1, &encrypted[..encrypted.len() - 1])
            .is_err()
    );
    assert_eq!(
        v.encrypt_record(None, &id, 1, &vec![0; MAX_RECORD + 1]),
        Err(AppError::Capacity)
    );
}
