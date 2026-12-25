use gen_policy::*;

#[test]
fn system_reads_without_leases_make_subsequent_kills_retire_private_pixels() {
    for resource in Resource::ALL {
        let mut policy = Policy::new();
        policy.set_locked(false, 0).unwrap();
        let revision = policy.privacy_revision();
        let stamp = policy.authorization_stamp(App::Notes);
        let audit = policy.audit().len();
        assert_eq!(policy.rule(App::Notes, resource), Rule::DENY);
        assert!(!policy.resource_was_issued(resource));

        policy.note_system_read(resource).unwrap();
        policy.note_system_read(resource).unwrap();

        assert!(policy.resource_was_issued(resource));
        assert_eq!(policy.privacy_revision(), revision);
        assert_eq!(policy.authorization_stamp(App::Notes), stamp);
        assert_eq!(policy.audit().len(), audit);
        assert_eq!(policy.rule(App::Notes, resource), Rule::DENY);
        assert_eq!(
            policy.open(App::Notes, resource, 0).unwrap_err(),
            Reason::NoGrant
        );
        policy.set_kill(resource, true, 1).unwrap();
        assert_eq!(policy.privacy_revision(), revision + 1);
    }
}

#[test]
fn refused_system_reads_never_mark_resource_provenance() {
    for resource in Resource::ALL {
        let mut policy = Policy::new();
        assert_eq!(policy.note_system_read(resource), Err(Reason::Locked));
        assert!(!policy.resource_was_issued(resource));
        policy.set_locked(false, 0).unwrap();
        let revision = policy.privacy_revision();
        policy.set_kill(resource, true, 0).unwrap();
        assert_eq!(policy.note_system_read(resource), Err(Reason::KillSwitch));
        assert!(!policy.resource_was_issued(resource));
        policy.set_kill(resource, false, 1).unwrap();
        policy.set_kill(resource, true, 2).unwrap();
        assert_eq!(policy.privacy_revision(), revision);
    }
}

#[test]
fn system_read_provenance_survives_lock_restoration_reauthorization_and_cloning() {
    let resource = Resource::MessagesRead;
    let mut policy = Policy::new();
    policy.set_locked(false, 0).unwrap();
    policy.note_system_read(resource).unwrap();
    policy.set_foreground(Some(App::Notes), 1).unwrap();
    policy.set_locked(true, 2).unwrap();
    policy
        .set_rule(App::Notes, resource, Rule::DENY, 2)
        .unwrap();
    policy
        .set_rule(App::Notes, resource, Rule::new(Mode::Always, None), 2)
        .unwrap();
    policy.set_kill(resource, true, 2).unwrap();
    assert_eq!(policy.note_system_read(resource), Err(Reason::Locked));
    policy.set_kill(resource, false, 3).unwrap();
    policy.set_locked(false, 3).unwrap();
    let mut restored = policy.clone();
    assert!(restored.resource_was_issued(resource));
    let revision = restored.privacy_revision();
    restored.set_kill(resource, true, 4).unwrap();
    assert_eq!(restored.privacy_revision(), revision + 1);
    assert_eq!(restored.note_system_read(resource), Err(Reason::KillSwitch));
    restored.set_kill(resource, false, 5).unwrap();
    restored.set_kill(resource, true, 6).unwrap();
    assert_eq!(restored.privacy_revision(), revision + 2);
}

#[test]
fn noting_system_provenance_does_not_consume_or_rearm_a_one_time_grant() {
    let resource = Resource::CallHistory;
    let mut policy = Policy::new();
    policy
        .set_rule(App::Notes, resource, Rule::new(Mode::Once, None), 0)
        .unwrap();
    policy.set_locked(false, 0).unwrap();
    let lease = policy.open(App::Notes, resource, 0).unwrap();
    policy.note_system_read(resource).unwrap();
    policy.authorize(App::Notes, &lease, 0).unwrap();
    policy.note_system_read(resource).unwrap();
    assert_eq!(
        policy.authorize(App::Notes, &lease, 0),
        Err(Reason::Exhausted)
    );
}

#[test]
fn unused_controls_keep_pixels_but_issued_access_stays_revocatory_after_focus_or_kill() {
    let mut policy = running();
    let original = policy.privacy_revision();
    assert!(policy.open(App::Notes, Resource::Bluetooth, 0).is_err());
    for enabled in [true, false, true, false] {
        policy.set_kill(Resource::Bluetooth, enabled, 1).unwrap();
        assert_eq!(policy.privacy_revision(), original);
        assert!(!policy.resource_was_issued(Resource::Bluetooth));
    }
    let lease = policy.open(App::Atlas, Resource::Microphone, 1).unwrap();
    policy.set_foreground(Some(App::Notes), 2).unwrap();
    assert_eq!(
        policy.authorize(App::Atlas, &lease, 2),
        Err(Reason::Revoked)
    );
    policy.set_kill(Resource::Microphone, true, 2).unwrap();
    assert!(policy.privacy_revision() > original);
    assert!(policy.open(App::Atlas, Resource::Microphone, 2).is_err());
    let retired = policy.privacy_revision();
    policy.set_kill(Resource::Microphone, false, 3).unwrap();
    assert_eq!(policy.privacy_revision(), retired);
    assert_eq!(
        policy.authorize(App::Atlas, &lease, 3),
        Err(Reason::Revoked)
    );
    let mut projected = policy.clone();
    projected.set_kill(Resource::Microphone, true, 4).unwrap();
    assert!(projected.privacy_revision() > retired);
}

fn running() -> Policy {
    let mut policy = Policy::new();
    policy
        .set_rule(
            App::Atlas,
            Resource::Microphone,
            Rule::new(Mode::Always, None),
            0,
        )
        .unwrap();
    policy.set_locked(false, 0).unwrap();
    policy
}

#[test]
fn activity_keeps_displayed_content_but_never_revives_foreground_leases() {
    let mut policy = running();
    let revision = policy.privacy_revision();
    let lease = policy.open(App::Atlas, Resource::Microphone, 0).unwrap();
    for foreground in [Some(App::Notes), Some(App::Atlas), None] {
        policy.set_foreground(foreground, 1).unwrap();
        assert_eq!(
            policy.authorize(App::Atlas, &lease, 1),
            Err(Reason::Revoked)
        );
        assert_eq!(policy.privacy_revision(), revision);
    }
    let lease = policy.open(App::Atlas, Resource::Microphone, 1).unwrap();
    // An audit ring rollover must neither force retirement nor hide a later
    // revocation. Repeated denials do not withdraw previously displayed data.
    for _ in 0..AUDIT_CAPACITY * 2 {
        policy.authorize(App::Atlas, &lease, 1).unwrap();
        assert_eq!(
            policy
                .open(App::Notes, Resource::Microphone, 1)
                .unwrap_err(),
            Reason::NoGrant
        );
    }
    assert!(policy.audit().overwritten() > 0);
    assert_eq!(policy.privacy_revision(), revision);
    policy
        .set_rule(App::Atlas, Resource::Microphone, Rule::DENY, 2)
        .unwrap();
    assert!(policy.privacy_revision() > revision);
    assert_eq!(
        policy.authorize(App::Atlas, &lease, 2),
        Err(Reason::Revoked)
    );
    assert_eq!(policy.clone().privacy_revision(), policy.privacy_revision());
}

#[test]
fn locked_restoration_and_unlock_reuse_only_the_public_cover() {
    let mut policy = running();
    let before = policy.privacy_revision();
    policy.set_locked(true, 1).unwrap();
    let covered = policy.privacy_revision();
    assert!(covered > before);
    policy
        .set_rule(App::Atlas, Resource::Microphone, Rule::DENY, 1)
        .unwrap();
    policy
        .set_rule(
            App::Atlas,
            Resource::Microphone,
            Rule::new(Mode::Always, None),
            1,
        )
        .unwrap();
    policy.set_kill(Resource::Microphone, true, 1).unwrap();
    assert_eq!(policy.privacy_revision(), covered);
    policy.set_kill(Resource::Microphone, false, 2).unwrap();
    policy.set_locked(false, 2).unwrap();
    assert_eq!(policy.privacy_revision(), covered);
    policy.open(App::Atlas, Resource::Microphone, 2).unwrap();
    policy.set_kill(Resource::Microphone, true, 3).unwrap();
    assert!(policy.privacy_revision() > covered);
    let killed = policy.privacy_revision();
    policy.set_kill(Resource::Microphone, false, 3).unwrap();
    assert_eq!(policy.privacy_revision(), killed);
}

#[test]
fn unaudited_removal_declaration_loss_sharing_and_faults_retire_private_content() {
    let mut policy = running();
    let app = policy.register(Permissions::ALL, 0).unwrap();
    let before = policy.privacy_revision();
    let audit = policy.audit().len();
    policy.unregister(app, 0).unwrap();
    assert_eq!(policy.audit().len(), audit);
    assert!(policy.privacy_revision() > before);
    let before = policy.privacy_revision();
    policy
        .update_declarations(App::Atlas, Permissions::NONE, 1)
        .unwrap();
    assert!(policy.privacy_revision() > before);
    policy
        .grant_share(App::Notes, App::Capture, DataClass::Text, 20, 1)
        .unwrap();
    let before = policy.privacy_revision();
    policy
        .revoke_share(App::Notes, App::Capture, DataClass::Text, 1)
        .unwrap();
    assert!(policy.privacy_revision() > before);
    let before = policy.privacy_revision();
    assert_eq!(policy.observe_time(0), Err(Reason::ClockRollback));
    assert!(policy.privacy_revision() > before);
    assert!(policy.locked());
    let mut emergency = running();
    let before = emergency.privacy_revision();
    emergency.emergency_stop(0).unwrap();
    assert!(emergency.privacy_revision() > before);
}

#[test]
fn expiry_is_not_an_audit_side_effect_and_retires_only_once_per_deadline() {
    let mut policy = running();
    policy
        .set_rule(
            App::Atlas,
            Resource::Microphone,
            Rule::new(Mode::Always, Some(10)),
            0,
        )
        .unwrap();
    policy
        .grant_share(App::Notes, App::Capture, DataClass::Text, 20, 0)
        .unwrap();
    let before = policy.privacy_revision();
    let audit = policy.audit().len();
    policy.observe_time(9).unwrap();
    assert_eq!(policy.privacy_revision(), before);
    policy.observe_time(10).unwrap();
    assert_eq!(policy.privacy_revision(), before + 1);
    assert_eq!(policy.audit().len(), audit);
    for now in 10..20 {
        assert_eq!(
            policy
                .open(App::Atlas, Resource::Microphone, now)
                .unwrap_err(),
            Reason::Expired
        );
        assert_eq!(policy.privacy_revision(), before + 1);
    }
    policy.observe_time(20).unwrap();
    assert_eq!(policy.privacy_revision(), before + 2);
    policy.observe_time(21).unwrap();
    assert_eq!(policy.privacy_revision(), before + 2);
}

#[test]
fn cancelled_or_extended_deadlines_do_not_retire_unrelated_content() {
    let mut policy = running();
    policy
        .set_rule(
            App::Atlas,
            Resource::Microphone,
            Rule::new(Mode::Always, Some(10)),
            0,
        )
        .unwrap();
    policy
        .set_rule(
            App::Atlas,
            Resource::Microphone,
            Rule::new(Mode::Always, None),
            1,
        )
        .unwrap();
    policy
        .grant_share(App::Notes, App::Capture, DataClass::Text, 15, 1)
        .unwrap();
    policy
        .grant_share(App::Notes, App::Capture, DataClass::Text, 30, 1)
        .unwrap();
    let before = policy.privacy_revision();
    policy.observe_time(10).unwrap();
    policy.observe_time(15).unwrap();
    assert_eq!(policy.privacy_revision(), before);
    policy
        .grant_share(App::Notes, App::Capture, DataClass::Text, 25, 16)
        .unwrap();
    assert!(policy.privacy_revision() > before);
    let before = policy.privacy_revision();
    policy.observe_time(25).unwrap();
    assert_eq!(policy.privacy_revision(), before + 1);
}
