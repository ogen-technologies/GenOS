use gen_app_contract::AppError;
use gen_crypto::{
    LocalVault,
    blob::{SEGMENT_BYTES, SegmentContext, validate_envelope},
};

#[test]
fn segmented_xgf3_is_bounded_authenticated_and_bound_to_all_owners() {
    let (mut vault, header, recovery) =
        LocalVault::create(&mut b"segmented local fixture".to_vec()).unwrap();
    let clear = vec![0x39; SEGMENT_BYTES];
    let context = SegmentContext {
        scope: [1; 32],
        blob: [2; 32],
        revision: 1,
        index: 4,
        plaintext_length: clear.len() as u32,
    };
    let encrypted = vault.encrypt_blob_segment(context, &clear).unwrap();
    assert_eq!(validate_envelope(&encrypted, clear.len()), Ok(()));
    assert_eq!(
        &**vault.decrypt_blob_segment(context, &encrypted).unwrap(),
        clear
    );
    for wrong in [
        SegmentContext {
            scope: [3; 32],
            ..context
        },
        SegmentContext {
            blob: [3; 32],
            ..context
        },
        SegmentContext {
            revision: 2,
            ..context
        },
        SegmentContext {
            index: 5,
            ..context
        },
        SegmentContext {
            plaintext_length: 1,
            ..context
        },
    ] {
        assert!(vault.decrypt_blob_segment(wrong, &encrypted).is_err());
    }
    let mut restored = LocalVault::recover(&header, &recovery).unwrap();
    assert_eq!(
        &**restored.decrypt_blob_segment(context, &encrypted).unwrap(),
        clear
    );
    let mut corrupt = encrypted.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    assert!(restored.decrypt_blob_segment(context, &corrupt).is_err());
    for end in [0, 1, 64, 67, encrypted.len() - 1] {
        assert_eq!(
            validate_envelope(&encrypted[..end], clear.len()),
            Err(AppError::Invalid)
        );
    }
    let mut malicious = encrypted.clone();
    malicious[64..68].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(
        validate_envelope(&malicious, clear.len()),
        Err(AppError::Invalid)
    );
    let oversized = SegmentContext {
        plaintext_length: (SEGMENT_BYTES + 1) as u32,
        ..context
    };
    assert!(vault.encrypt_blob_segment(oversized, &clear).is_err());
}

#[test]
fn empty_and_partial_segments_are_complete_xgf3_containers() {
    let (mut vault, _, _) = LocalVault::create(&mut b"empty segmented fixture".to_vec()).unwrap();
    for clear in [&[][..], &b"message attachment"[..]] {
        let context = SegmentContext {
            scope: [1; 32],
            blob: [4; 32],
            revision: 2,
            index: 0,
            plaintext_length: clear.len() as u32,
        };
        let encrypted = vault.encrypt_blob_segment(context, clear).unwrap();
        assert_eq!(
            &**vault.decrypt_blob_segment(context, &encrypted).unwrap(),
            clear
        );
        let mut trailing = encrypted;
        trailing.push(0);
        assert!(vault.decrypt_blob_segment(context, &trailing).is_err());
    }
}
