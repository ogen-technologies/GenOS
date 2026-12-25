use gen_app_contract::system::{Feature, SystemContext};

#[test]
fn local_persistence_is_independent_of_cloud_and_legacy_wire_is_unchanged() {
    let context = SystemContext {
        persistent_data: true,
        ..SystemContext::default()
    };
    assert!(context.allows(Feature::SaveContact));
    assert!(context.allows(Feature::PersistentData));
    assert!(!context.allows(Feature::Cloud));
    assert!(!context.account);
    let current = context.encode_v2();
    assert_eq!(current[4], 2);
    assert_eq!(SystemContext::decode(&current), Ok(context));
    let legacy = context.encode();
    assert_eq!(legacy, SystemContext::default().encode());
    let legacy_decoded = SystemContext::decode(&legacy).unwrap();
    assert!(!legacy_decoded.persistent_data);
    assert!(!legacy_decoded.account);
    let account = SystemContext {
        account: true,
        ..SystemContext::default()
    };
    let old_account = SystemContext::decode(&account.encode()).unwrap();
    assert!(old_account.account && old_account.allows(Feature::PersistentData));
}

#[test]
fn protocol_versions_reject_unknown_bits_and_padding_without_granting_capabilities() {
    for version in [1, 2] {
        let context = SystemContext::default();
        let mut wire = if version == 1 {
            context.encode()
        } else {
            context.encode_v2()
        };
        wire[7] |= if version == 1 { 4 } else { 8 };
        assert!(SystemContext::decode(&wire).is_err());
        wire[7] = 0;
        wire[63] = 1;
        assert!(SystemContext::decode(&wire).is_err());
        wire[63] = 0;
        wire[4] = 3;
        assert!(SystemContext::decode(&wire).is_err());
    }
}
