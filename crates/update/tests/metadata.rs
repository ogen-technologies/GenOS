mod common;
#[test]
fn identifiers_cannot_be_paths_or_parent_segments() {
    for value in [".", "..", "../foo", "/foo", "-foo", "a\\b", ""] {
        assert!(!gen_update::identifier(value));
    }
    for value in ["qemu-virt", "gic2", "0.1.0"] {
        assert!(gen_update::identifier(value));
    }
}
use common::*;
use gen_update::{
    Error,
    metadata::{Checkpoint, TrustedRoot, canonical, verify},
    sha256,
};
use serde_json::json;
#[test]
fn signatures_threshold_pinning_context_and_rotation() {
    let mut f = Fixture::new(b"kernel");
    let mut root = f.trust();
    let one = f.signed(&f.root, &[0]);
    assert!(TrustedRoot::bootstrap(&one, sha256(&one)).is_err());
    let duplicate = f.signed(&f.root, &[0, 0]);
    assert!(TrustedRoot::bootstrap(&duplicate, sha256(&duplicate)).is_err());
    let valid = f.signed(&f.root, &[0, 1]);
    assert!(TrustedRoot::bootstrap(&valid, [0; 32]).is_err());
    f.root["version"] = json!(3);
    assert_eq!(
        root.rotate(&f.signed(&f.root, &[0, 1]), 1_800_000_000),
        Err(Error::Rollback)
    );
    f.root["version"] = json!(2);
    root.rotate(&f.signed(&f.root, &[0, 1]), 1_800_000_000)
        .unwrap();
    assert_eq!(root.version(), 2);
    let wrong = f.signed(&f.root, &[3, 4]);
    assert!(root.rotate(&wrong, 1_800_000_000).is_err());
}
#[test]
fn metadata_chain_rejects_freeze_rollback_mix_and_match_and_unsigned_target() {
    let f = Fixture::new(b"kernel");
    let root = f.trust();
    let (target, checkpoint) = f.target();
    assert_eq!(target.length(), 6);
    assert_eq!(target.hash(), sha256(b"kernel"));
    let ts = f.signed(&f.timestamp, &[4]);
    let sn = f.signed(&f.snapshot, &[4]);
    let tg = f.signed(&f.targets, &[3]);
    let check = |cp: &Checkpoint, now| verify(&root, &ts, &sn, &tg, cp, now, "qemu-virt/gic2");
    assert!(check(&checkpoint, 1_800_000_001).is_ok());
    assert_eq!(
        check(&checkpoint, 1_799_999_999).err(),
        Some(Error::Rollback)
    );
    assert_eq!(
        check(&checkpoint, 2_000_000_000).err(),
        Some(Error::Expired)
    );
    let mut higher = checkpoint.clone();
    higher.targets += 1;
    assert_eq!(check(&higher, 1_800_000_000).err(), Some(Error::Rollback));
    let mut changed = f.targets.clone();
    changed["targets"]["qemu-virt/gic2"]["length"] = json!(7);
    assert!(
        verify(
            &root,
            &ts,
            &sn,
            &f.signed(&changed, &[3]),
            &Checkpoint::default(),
            1_800_000_000,
            "qemu-virt/gic2"
        )
        .is_err()
    );
    assert!(
        verify(
            &root,
            &ts,
            &sn,
            &f.signed(&f.targets, &[4]),
            &Checkpoint::default(),
            1_800_000_000,
            "qemu-virt/gic2"
        )
        .is_err()
    );
    let mut same = checkpoint.clone();
    same.timestamp_hash = "0".repeat(64);
    assert_eq!(check(&same, 1_800_000_000).err(), Some(Error::Rollback));
}
#[test]
fn canonical_and_release_contracts_reject_ambiguous_or_private_payloads() {
    assert!(canonical(&json!({"number":1.5})).is_err());
    assert!(canonical(&json!({"number":9_007_199_254_740_992_u64})).is_err());
    assert!(canonical(&json!({"text":"line\nbreak"})).is_err());
    let mut r = release(2);
    r.scope = "unit".into();
    assert!(r.validate().is_err());
    r.scope = "target".into();
    r.os_version = "01.2.0".into();
    assert!(r.validate().is_err());
    r.os_version = "1.2.0-rc.1".into();
    assert!(r.validate().is_ok());
    r.rollback_data_schema = 2;
    assert!(r.validate().is_err());
    let mut r = release(2);
    r.sequence = 9_007_199_254_740_992;
    assert!(r.validate().is_err());
}
