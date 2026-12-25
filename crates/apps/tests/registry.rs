use gen_app_contract::*;
use gen_apps::{ApplicationManager, Lifecycle};
use gen_policy::Reason;
fn manifest(version: u64, permissions: Permissions) -> AppManifest {
    AppManifest {
        target: None,
        bundle: Text::literal("org.example.counter"),
        name: Text::literal("Compteur"),
        description: Text::literal("Données privées"),
        version,
        abi: 4,
        permissions,
        data_schema: 1,
        icon_color: 0x85cbb5,
        fields: [None; FIELD_CAPACITY],
        integration: None,
    }
}
fn unlocked() -> ApplicationManager {
    let mut manager = ApplicationManager::new();
    manager.trusted_policy_mut().set_locked(false, 0).unwrap();
    manager
}
#[test]
fn authenticated_restoration_stages_only_absent_stopped_entries_under_lock() {
    let mut manager = ApplicationManager::new();
    let id = AppId([1; 32]);
    let before = manager.policy().privacy_revision();
    assert_eq!(
        manager.activate_verified(id, [2; 32], manifest(1, Permissions::ALL), [3; 32], 0),
        Err(AppError::Locked)
    );
    let subject = manager
        .restore_verified(id, [2; 32], manifest(1, Permissions::ALL), [3; 32], 0)
        .unwrap();
    assert_eq!(manager.policy().privacy_revision(), before);
    assert_eq!(manager.get(id).unwrap().lifecycle, Lifecycle::Stopped);
    assert_eq!(
        manager.policy().rule(subject, Resource::Microphone),
        Rule::DENY
    );
    assert_eq!(manager.launch(id, 0), Err(AppError::Locked));
    assert_eq!(
        manager.restore_verified(id, [2; 32], manifest(2, Permissions::ALL), [4; 32], 0),
        Err(AppError::Denied)
    );
    assert_eq!(manager.get(id).unwrap().manifest.version, 1);
    manager.trusted_policy_mut().set_locked(false, 0).unwrap();
    assert_eq!(
        manager.restore_verified(
            AppId([5; 32]),
            [2; 32],
            manifest(1, Permissions::ALL),
            [3; 32],
            0
        ),
        Err(AppError::Denied)
    );
    manager.launch(id, 0).unwrap();
}
#[test]
fn reinstall_cannot_reuse_a_principal_lease_or_instance() {
    let mut manager = unlocked();
    let id = AppId([1; 32]);
    let p = Permissions::NONE.with(Resource::Microphone);
    let old = manager
        .activate_verified(id, [2; 32], manifest(1, p), [3; 32], 1)
        .unwrap();
    manager
        .trusted_policy_mut()
        .set_rule(old, Resource::Microphone, Rule::new(Mode::Always, None), 1)
        .unwrap();
    let lease = manager
        .trusted_policy_mut()
        .open(old, Resource::Microphone, 1)
        .unwrap();
    let instance = manager.launch(id, 1).unwrap();
    manager.uninstall(id, 2).unwrap();
    let new = manager
        .activate_verified(id, [2; 32], manifest(1, p), [3; 32], 3)
        .unwrap();
    assert_eq!(old.index(), new.index());
    assert_ne!(old, new);
    assert_eq!(manager.policy().rule(new, Resource::Microphone), Rule::DENY);
    assert!(
        manager
            .trusted_policy_mut()
            .authorize(old, &lease, 3)
            .is_err()
    );
    assert!(
        manager
            .trusted_policy_mut()
            .authorize(new, &lease, 3)
            .is_err()
    );
    assert!(manager.validate_instance(instance).is_err());
}
#[test]
fn declarations_are_a_ceiling_and_update_additions_are_denied() {
    let mut manager = unlocked();
    let id = AppId([1; 32]);
    let subject = manager
        .activate_verified(
            id,
            [2; 32],
            manifest(1, Permissions::NONE.with(Resource::Microphone)),
            [3; 32],
            0,
        )
        .unwrap();
    assert_eq!(
        manager.trusted_policy_mut().set_rule(
            subject,
            Resource::Internet,
            Rule::new(Mode::Always, None),
            0
        ),
        Err(Reason::NoGrant)
    );
    manager
        .trusted_policy_mut()
        .set_rule(
            subject,
            Resource::Microphone,
            Rule::new(Mode::Always, None),
            0,
        )
        .unwrap();
    let old = manager.launch(id, 0).unwrap();
    manager
        .activate_verified(
            id,
            [2; 32],
            manifest(2, Permissions::NONE.with(Resource::Internet)),
            [4; 32],
            1,
        )
        .unwrap();
    assert_eq!(
        manager.policy().rule(subject, Resource::Microphone),
        Rule::DENY
    );
    assert_eq!(
        manager.policy().rule(subject, Resource::Internet),
        Rule::DENY
    );
    assert!(manager.validate_instance(old).is_err());
    assert_eq!(
        manager.activate_verified(id, [2; 32], manifest(1, Permissions::ALL), [3; 32], 1),
        Err(AppError::Downgrade)
    );
}
#[test]
fn publisher_and_system_identity_cannot_be_replaced() {
    let mut manager = unlocked();
    let id = AppId([1; 32]);
    manager
        .activate_verified(id, [2; 32], manifest(1, Permissions::NONE), [3; 32], 0)
        .unwrap();
    assert_eq!(
        manager.activate_verified(id, [9; 32], manifest(2, Permissions::ALL), [3; 32], 1),
        Err(AppError::Denied)
    );
    assert_eq!(
        manager.activate_verified(
            AppId::Settings,
            [2; 32],
            manifest(1, Permissions::NONE),
            [3; 32],
            1
        ),
        Err(AppError::Denied)
    );
    assert_eq!(manager.uninstall(AppId::Settings, 1), Err(AppError::Denied));
}

#[test]
fn provenance_is_assigned_by_registry_and_system_namespace_is_reserved() {
    use gen_apps::ApplicationOrigin;
    let mut manager = unlocked();
    assert_eq!(
        manager.get(AppId::Settings).unwrap().origin(),
        ApplicationOrigin::System
    );
    assert_eq!(
        manager.get(AppId::Contacts).unwrap().origin(),
        ApplicationOrigin::Bundled
    );
    let id = AppId([9; 32]);
    let mut m = manifest(1, Permissions::NONE);
    m.bundle = Text::literal("os.settings");
    assert_eq!(
        manager.activate_verified(id, [2; 32], m, [3; 32], 0),
        Err(AppError::Denied)
    );
    manager
        .activate_verified(id, [2; 32], manifest(1, Permissions::NONE), [3; 32], 0)
        .unwrap();
    assert_eq!(
        manager.get(id).unwrap().origin(),
        ApplicationOrigin::Installed
    );
}
#[test]
fn navigation_revokes_foreground_handles_and_old_events() {
    let mut manager = unlocked();
    let id = AppId([1; 32]);
    let subject = manager
        .activate_verified(
            id,
            [2; 32],
            manifest(1, Permissions::NONE.with(Resource::Microphone)),
            [3; 32],
            0,
        )
        .unwrap();
    let first = manager.launch(id, 0).unwrap();
    manager
        .trusted_policy_mut()
        .set_rule(
            subject,
            Resource::Microphone,
            Rule::new(Mode::Foreground, None),
            0,
        )
        .unwrap();
    let lease = manager
        .trusted_policy_mut()
        .open(subject, Resource::Microphone, 0)
        .unwrap();
    manager.leave_foreground(1).unwrap();
    assert_eq!(manager.get(id).unwrap().lifecycle, Lifecycle::Suspended);
    let second = manager.launch(id, 2).unwrap();
    assert!(
        manager
            .trusted_policy_mut()
            .authorize(subject, &lease, 2)
            .is_err()
    );
    assert!(manager.validate_instance(first).is_err());
    assert!(manager.validate_instance(second).is_ok());
    manager.stop(second, true, 3).unwrap();
    assert!(manager.validate_instance(second).is_err());
}

#[test]
fn resume_preserves_instance_and_close_revokes_it_without_uninstalling() {
    let mut manager = unlocked();
    let id = AppId([41; 32]);
    manager
        .activate_verified(id, [2; 32], manifest(1, Permissions::NONE), [3; 32], 0)
        .unwrap();
    let first = manager.launch(id, 1).unwrap();
    manager.leave_foreground(2).unwrap();
    assert_eq!(manager.get(id).unwrap().lifecycle, Lifecycle::Suspended);
    assert_eq!(manager.policy().foreground(), None);
    assert_eq!(manager.resume(id, 3).unwrap(), first);
    assert_eq!(manager.policy().foreground(), Some(first.subject));
    manager.close(id, 4).unwrap();
    assert_eq!(manager.get(id).unwrap().lifecycle, Lifecycle::Stopped);
    assert!(manager.validate_instance(first).is_err());
    assert!(manager.resume(id, 5).is_err());
    let second = manager.launch(id, 6).unwrap();
    assert_ne!(first, second);
    manager.close_all(7).unwrap();
    assert!(manager.validate_instance(second).is_err());
    assert!(manager.get(id).is_some());
    manager.trusted_policy_mut().set_locked(true, 8).unwrap();
    assert_eq!(manager.resume(id, 9), Err(AppError::Locked));
}
