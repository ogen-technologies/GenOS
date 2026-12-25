use gen_crypto::{LocalVault, VaultHeader};
use gen_system::credential::Method;
#[test]
fn pin_phrase_header_binding_and_rotation_preserve_data() {
    let mut pin = *b"876543210987";
    let (mut vault, header, _) = LocalVault::create_with_method(Method::Pin, &mut pin).unwrap();
    assert_eq!(pin, [0; 12]);
    // Twelve digits are valid for both methods; changing the method must still
    // fail authentication even with exactly the same credential bytes.
    let mut altered = header.encode();
    altered[gen_crypto::BOOT_HEADER_BYTES] = Method::Passphrase as u8;
    assert!(
        LocalVault::unlock(
            &VaultHeader::decode(&altered).unwrap(),
            &mut b"876543210987".to_vec()
        )
        .is_err()
    );
    let mut retired = header.encode();
    retired[gen_crypto::BOOT_HEADER_BYTES] = 2;
    assert!(
        VaultHeader::decode(&retired).is_err(),
        "retired method identifiers fail before KDF"
    );
    let object = [9; 32];
    let scope = [7; 32];
    let cipher = vault
        .encrypt_scoped(&scope, &object, 1, b"private account data")
        .unwrap();
    let mut phrase = *b"my private phrase";
    let next = vault
        .change_credential(&header, &mut phrase, Method::Passphrase)
        .unwrap();
    assert!(phrase.iter().all(|&b| b == 0));
    let decoded = VaultHeader::decode(&next.encode()).unwrap();
    assert!(LocalVault::unlock(&decoded, &mut b"my private phrasf".to_vec()).is_err());
    let mut restored = LocalVault::unlock(&decoded, &mut b"my private phrase".to_vec()).unwrap();
    assert_eq!(
        &**restored
            .decrypt_scoped(&scope, &object, 1, &cipher)
            .unwrap(),
        b"private account data"
    );
    assert!(
        restored
            .decrypt_scoped(&[8; 32], &object, 1, &cipher)
            .is_err()
    );
}

#[test]
fn pin_to_pattern_rotation_preserves_ciphertext_and_authenticates_the_method_and_gesture() {
    let mut pin = *b"87654321";
    let (mut vault, header, _) = LocalVault::create_with_method(Method::Pin, &mut pin).unwrap();
    let (scope, object) = ([5; 32], [7; 32]);
    let cipher = vault
        .encrypt_scoped(&scope, &object, 1, b"existing encrypted data")
        .unwrap();
    let mut gesture = [0, 1, 2, 5, 4, 3];
    let next = vault
        .change_credential(&header, &mut gesture, Method::Pattern)
        .unwrap();
    assert_eq!(gesture, [0; 6]);
    let next = VaultHeader::decode(&next.encode()).unwrap();
    assert_eq!(next.method, Method::Pattern);
    assert!(LocalVault::unlock(&next, &mut [0, 1, 2, 5, 8, 7]).is_err());
    let mut restored = LocalVault::unlock(&next, &mut [0, 1, 2, 5, 4, 3]).unwrap();
    assert_eq!(
        &**restored
            .decrypt_scoped(&scope, &object, 1, &cipher)
            .unwrap(),
        b"existing encrypted data"
    );
    let mut tampered = next.encode();
    tampered[gen_crypto::BOOT_HEADER_BYTES] = Method::Pin as u8;
    assert!(
        LocalVault::unlock(
            &VaultHeader::decode(&tampered).unwrap(),
            &mut b"87654321".to_vec()
        )
        .is_err()
    );
}
