use gen_app_contract::AppId;
use gen_crypto::{LocalVault, RecoveryKey, VaultHeader};

#[test]
fn recovery_password_rotation_and_record_contexts_survive_restart() {
    let mut password = *b"une phrase secrete assez longue";
    let (mut vault, header, recovery) = LocalVault::create(&mut password).unwrap();
    assert!(password.iter().all(|&b| b == 0));
    let header = VaultHeader::decode(&header.encode()).unwrap();
    let alice = AppId([1; 32]);
    let bob = AppId([2; 32]);
    let wrapped = vault.create_application_key(alice).unwrap();
    vault.create_application_key(bob).unwrap();
    let object = [9; 32];
    let ciphertext = vault
        .encrypt_record(Some(alice), &object, 5, b"secret local")
        .unwrap();
    assert!(!ciphertext.windows(12).any(|w| w == b"secret local"));
    for (owner, id, revision) in [
        (Some(bob), object, 5),
        (None, object, 5),
        (Some(alice), [8; 32], 5),
        (Some(alice), object, 4),
    ] {
        assert!(
            vault
                .decrypt_record(owner, &id, revision, &ciphertext)
                .is_err()
        );
    }
    let mut damaged = ciphertext.clone();
    let last = damaged.len() - 1;
    damaged[last] ^= 1;
    assert!(
        vault
            .decrypt_record(Some(alice), &object, 5, &damaged)
            .is_err()
    );
    drop(vault);
    let mut code = recovery.display_code();
    let recovery = RecoveryKey::parse(code.as_mut()).unwrap();
    assert!(code.iter().all(|&b| b == 0));
    let mut restored = LocalVault::recover(&header, &recovery).unwrap();
    assert!(restored.load_application_key(bob, &wrapped).is_err());
    restored.load_application_key(alice, &wrapped).unwrap();
    assert_eq!(
        &**restored
            .decrypt_record(Some(alice), &object, 5, &ciphertext)
            .unwrap(),
        b"secret local"
    );
    let mut replacement = *b"une nouvelle phrase de passe";
    let rotated = restored.change_password(&header, &mut replacement).unwrap();
    assert!(replacement.iter().all(|&b| b == 0));
    let mut old_password = *b"une phrase secrete assez longue";
    assert!(LocalVault::unlock(&rotated, &mut old_password).is_err());
    assert!(old_password.iter().all(|&b| b == 0));
    let mut next_password = *b"une nouvelle phrase de passe";
    let mut unlocked = LocalVault::unlock(&rotated, &mut next_password).unwrap();
    unlocked.load_application_key(alice, &wrapped).unwrap();
    assert_eq!(
        &**unlocked
            .decrypt_record(Some(alice), &object, 5, &ciphertext)
            .unwrap(),
        b"secret local"
    );
    unlocked.forget_application(alice);
    assert!(
        unlocked
            .decrypt_record(Some(alice), &object, 5, &ciphertext)
            .is_err()
    );
    assert!(LocalVault::recover(&rotated, &recovery).is_ok());
}

#[test]
fn invalid_secrets_are_erased_and_headers_are_strict() {
    let mut short = *b"court";
    assert!(LocalVault::create(&mut short).is_err());
    assert_eq!(short, [0; 5]);
    let mut bad = [b'x'; 72];
    assert!(RecoveryKey::parse(&mut bad).is_err());
    assert_eq!(bad, [0; 72]);
    for size in [0, 8, 100, 263, 265] {
        assert!(VaultHeader::decode(&vec![0; size]).is_err());
    }
}
