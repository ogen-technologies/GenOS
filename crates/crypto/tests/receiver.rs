use gen_crypto::{LocalVault, receiver};

#[test]
fn receipt_requires_writer_mac_and_private_vault_with_bound_scope_and_object() {
    let (mut vault, header, recovery) =
        LocalVault::create(&mut b"receipt test password".to_vec()).unwrap();
    let scope = [4; 32];
    let object = [5; 32];
    let key = vault.create_receipt_receiver(&scope).unwrap();
    let writer = vault.receipt_writer(&scope).unwrap();
    let envelope = writer
        .seal(&key.public, &scope, &object, b"private operator message")
        .unwrap();
    drop(vault); // The retained writer can encrypt and authenticate but has no reading key.
    let next = writer
        .seal(&key.public, &scope, &[6; 32], b"arrived locked")
        .unwrap();
    let mut vault = LocalVault::recover(&header, &recovery).unwrap();
    assert_eq!(
        &**vault
            .open_receipt(&scope, &object, &key.sealed, &envelope)
            .unwrap(),
        b"private operator message"
    );
    assert_eq!(
        &**vault
            .open_receipt(&scope, &[6; 32], &key.sealed, &next)
            .unwrap(),
        b"arrived locked"
    );
    assert!(
        vault
            .open_receipt(&[9; 32], &object, &key.sealed, &envelope)
            .is_err()
    );
    assert!(
        vault
            .open_receipt(&scope, &[9; 32], &key.sealed, &envelope)
            .is_err()
    );
    let mut forged = receiver::seal(
        &key.public,
        &scope,
        &object,
        b"forged public-only ciphertext",
    )
    .unwrap();
    forged.extend_from_slice(&[0; 32]);
    assert!(
        vault
            .open_receipt(&scope, &object, &key.sealed, &forged)
            .is_err()
    );
    for position in [0, 90, envelope.len() / 2, envelope.len() - 1] {
        let mut corrupt = envelope.clone();
        corrupt[position] ^= 1;
        assert!(
            vault
                .open_receipt(&scope, &object, &key.sealed, &corrupt)
                .is_err()
        );
    }
    for length in [0, 80, envelope.len() - 1] {
        assert!(
            vault
                .open_receipt(&scope, &object, &key.sealed, &envelope[..length])
                .is_err()
        );
    }
}
