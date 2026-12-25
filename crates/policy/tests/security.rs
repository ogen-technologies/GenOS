use gen_policy::*;

fn running() -> Policy {
    let mut policy = Policy::new();
    policy.set_locked(false, 0).unwrap();
    policy.set_foreground(Some(App::Atlas), 0).unwrap();
    policy
}

#[test]
fn share_preflight_does_not_consume_or_bypass_later_revocation() {
    let mut policy = running();
    grant(&mut policy, App::Atlas, Resource::DataShare, Mode::Once);
    policy
        .grant_share(App::Atlas, App::Notes, DataClass::Text, 100, 0)
        .unwrap();
    let lease = policy
        .open_share(App::Atlas, App::Notes, DataClass::Text, 0)
        .unwrap();
    assert_eq!(
        policy.blocked_reason(App::Atlas, Resource::DataShare, 0),
        None
    );
    policy
        .revoke_share(App::Atlas, App::Notes, DataClass::Text, 0)
        .unwrap();
    assert_eq!(
        policy.authorize_share(App::Atlas, &lease, App::Notes, DataClass::Text, 0),
        Err(Reason::ShareNotGranted)
    );
    assert_eq!(
        policy.blocked_reason(App::Atlas, Resource::DataShare, 0),
        None
    );
}

fn grant(policy: &mut Policy, app: App, resource: Resource, mode: Mode) {
    policy
        .set_rule(app, resource, Rule::new(mode, Some(100)), 0)
        .unwrap();
}

#[test]
fn every_app_and_resource_is_denied_by_default() {
    let mut policy = running();
    for app in App::ALL {
        for resource in Resource::ALL {
            assert_eq!(policy.open(app, resource, 0).unwrap_err(), Reason::NoGrant);
        }
    }
}

#[test]
fn boot_is_locked() {
    let mut policy = Policy::new();
    grant(&mut policy, App::Atlas, Resource::Microphone, Mode::Always);
    assert_eq!(
        policy
            .open(App::Atlas, Resource::Microphone, 0)
            .unwrap_err(),
        Reason::Locked
    );
}

#[test]
fn permissions_do_not_imply_other_subjects_or_resources() {
    let mut policy = running();
    grant(
        &mut policy,
        App::Atlas,
        Resource::LocationApproximate,
        Mode::Always,
    );
    assert!(
        policy
            .open(App::Atlas, Resource::LocationApproximate, 0)
            .is_ok()
    );
    assert_eq!(
        policy
            .open(App::Atlas, Resource::LocationPrecise, 0)
            .unwrap_err(),
        Reason::NoGrant
    );
    assert_eq!(
        policy
            .open(App::Notes, Resource::LocationApproximate, 0)
            .unwrap_err(),
        Reason::NoGrant
    );
}

#[test]
fn one_shot_budget_is_shared_by_all_outstanding_handles() {
    let mut policy = running();
    grant(&mut policy, App::Atlas, Resource::Microphone, Mode::Once);
    let first = policy.open(App::Atlas, Resource::Microphone, 0).unwrap();
    let second = policy.open(App::Atlas, Resource::Microphone, 0).unwrap();
    assert_eq!(policy.authorize(App::Atlas, &first, 1), Ok(()));
    assert_eq!(
        policy.authorize(App::Atlas, &second, 1),
        Err(Reason::Exhausted)
    );
    assert_eq!(
        policy.authorize(App::Atlas, &first, 1),
        Err(Reason::Exhausted)
    );
}

#[test]
fn stolen_handle_is_rejected_without_consuming_owner_budget() {
    let mut policy = running();
    grant(&mut policy, App::Atlas, Resource::CameraRear, Mode::Once);
    let lease = policy.open(App::Atlas, Resource::CameraRear, 0).unwrap();
    assert_eq!(
        policy.authorize(App::Notes, &lease, 0),
        Err(Reason::WrongSubject)
    );
    assert_eq!(policy.authorize(App::Atlas, &lease, 0), Ok(()));
}

#[test]
fn foreground_rules_are_checked_at_open_and_use() {
    let mut policy = running();
    grant(
        &mut policy,
        App::Notes,
        Resource::Microphone,
        Mode::Foreground,
    );
    assert_eq!(
        policy
            .open(App::Notes, Resource::Microphone, 0)
            .unwrap_err(),
        Reason::Background
    );
    policy.set_foreground(Some(App::Notes), 1).unwrap();
    let lease = policy.open(App::Notes, Resource::Microphone, 1).unwrap();
    policy.set_foreground(None, 2).unwrap();
    assert_eq!(
        policy.authorize(App::Notes, &lease, 2),
        Err(Reason::Revoked)
    );
    policy.set_foreground(Some(App::Notes), 3).unwrap();
    assert_eq!(
        policy.authorize(App::Notes, &lease, 3),
        Err(Reason::Revoked)
    );
}

#[test]
fn expiry_is_exclusive_and_applies_to_open_handles() {
    let mut policy = running();
    grant(&mut policy, App::Atlas, Resource::CameraRear, Mode::Always);
    let lease = policy.open(App::Atlas, Resource::CameraRear, 0).unwrap();
    assert_eq!(policy.authorize(App::Atlas, &lease, 99), Ok(()));
    assert_eq!(
        policy.authorize(App::Atlas, &lease, 100),
        Err(Reason::Expired)
    );
    assert_eq!(
        policy
            .open(App::Atlas, Resource::CameraRear, 100)
            .unwrap_err(),
        Reason::Expired
    );
}

#[test]
fn expired_grant_cannot_be_installed() {
    let mut policy = running();
    assert_eq!(
        policy.set_rule(
            App::Atlas,
            Resource::Microphone,
            Rule::new(Mode::Once, Some(3)),
            3
        ),
        Err(Reason::InvalidExpiry)
    );
    assert_eq!(policy.rule(App::Atlas, Resource::Microphone), Rule::DENY);
}

#[test]
fn clock_rollback_permanently_fails_closed() {
    let mut policy = running();
    grant(&mut policy, App::Atlas, Resource::Microphone, Mode::Always);
    let lease = policy.open(App::Atlas, Resource::Microphone, 20).unwrap();
    assert_eq!(
        policy.authorize(App::Atlas, &lease, 19),
        Err(Reason::ClockRollback)
    );
    assert!(policy.locked());
    assert!(Resource::ALL.into_iter().all(|r| policy.killed(r)));
    assert_eq!(policy.set_locked(false, 21), Err(Reason::ClockRollback));
    assert_eq!(
        policy.authorize(App::Atlas, &lease, 21),
        Err(Reason::ClockRollback)
    );
}

#[test]
fn revoke_and_regrant_never_revives_old_lease() {
    let mut policy = running();
    grant(&mut policy, App::Atlas, Resource::Microphone, Mode::Always);
    let lease = policy.open(App::Atlas, Resource::Microphone, 0).unwrap();
    policy
        .set_rule(App::Atlas, Resource::Microphone, Rule::DENY, 1)
        .unwrap();
    assert_eq!(
        policy.authorize(App::Atlas, &lease, 1),
        Err(Reason::Revoked)
    );
    policy
        .set_rule(
            App::Atlas,
            Resource::Microphone,
            Rule::new(Mode::Always, None),
            2,
        )
        .unwrap();
    assert_eq!(
        policy.authorize(App::Atlas, &lease, 2),
        Err(Reason::Revoked)
    );
}

#[test]
fn kill_switch_invalidates_handles_even_after_reenable() {
    let mut policy = running();
    grant(&mut policy, App::Atlas, Resource::CameraRear, Mode::Always);
    let lease = policy.open(App::Atlas, Resource::CameraRear, 0).unwrap();
    policy.set_kill(Resource::CameraRear, true, 1).unwrap();
    assert_eq!(
        policy
            .open(App::Atlas, Resource::CameraRear, 1)
            .unwrap_err(),
        Reason::KillSwitch
    );
    policy.set_kill(Resource::CameraRear, false, 2).unwrap();
    assert_eq!(
        policy.authorize(App::Atlas, &lease, 2),
        Err(Reason::Revoked)
    );
}

#[test]
fn lock_unlock_never_revives_old_lease() {
    let mut policy = running();
    grant(&mut policy, App::Atlas, Resource::Microphone, Mode::Always);
    let lease = policy.open(App::Atlas, Resource::Microphone, 0).unwrap();
    policy.set_locked(true, 1).unwrap();
    policy.set_locked(false, 2).unwrap();
    assert_eq!(
        policy.authorize(App::Atlas, &lease, 2),
        Err(Reason::Revoked)
    );
}

#[test]
fn emergency_stop_clears_rules_and_keeps_kills_after_unlock() {
    let mut policy = running();
    grant(&mut policy, App::Atlas, Resource::CameraRear, Mode::Always);
    let lease = policy.open(App::Atlas, Resource::CameraRear, 0).unwrap();
    policy.emergency_stop(1).unwrap();
    policy.set_locked(false, 2).unwrap();
    for app in App::ALL {
        for resource in Resource::ALL {
            assert_eq!(policy.rule(app, resource), Rule::DENY);
            assert_eq!(
                policy.open(app, resource, 2).unwrap_err(),
                Reason::KillSwitch
            );
        }
    }
    assert_eq!(
        policy.authorize(App::Atlas, &lease, 2),
        Err(Reason::Revoked)
    );
}

fn sharing() -> (Policy, Lease) {
    let mut policy = running();
    grant(&mut policy, App::Atlas, Resource::DataShare, Mode::Once);
    policy
        .grant_share(App::Atlas, App::Notes, DataClass::Text, 10, 0)
        .unwrap();
    let lease = policy.open(App::Atlas, Resource::DataShare, 0).unwrap();
    (policy, lease)
}

#[test]
fn sharing_needs_exact_recipient_and_data_class() {
    let (mut policy, lease) = sharing();
    assert_eq!(
        policy.authorize_share(App::Atlas, &lease, App::Capture, DataClass::Text, 0),
        Err(Reason::ShareNotGranted)
    );
    assert_eq!(
        policy.authorize_share(App::Atlas, &lease, App::Notes, DataClass::Photo, 0),
        Err(Reason::ShareNotGranted)
    );
    assert_eq!(
        policy.authorize_share(App::Atlas, &lease, App::Notes, DataClass::Text, 0),
        Ok(())
    );
    assert_eq!(
        policy.authorize_share(App::Atlas, &lease, App::Notes, DataClass::Text, 0),
        Err(Reason::Exhausted)
    );
}

#[test]
fn generic_authorization_cannot_bypass_destination_checks() {
    let (mut policy, lease) = sharing();
    assert_eq!(
        policy.authorize(App::Atlas, &lease, 0),
        Err(Reason::ShareNotGranted)
    );
    assert_eq!(
        policy.authorize_share(App::Atlas, &lease, App::Notes, DataClass::Text, 0),
        Ok(())
    );
}

#[test]
fn another_resource_cannot_authorize_sharing() {
    let (mut policy, _) = sharing();
    grant(&mut policy, App::Atlas, Resource::FilesRead, Mode::Always);
    let lease = policy.open(App::Atlas, Resource::FilesRead, 0).unwrap();
    assert_eq!(
        policy.authorize_share(App::Atlas, &lease, App::Notes, DataClass::Text, 0),
        Err(Reason::ShareNotGranted)
    );
}

#[test]
fn sharing_grants_expire_and_revoke_on_existing_handles() {
    let (mut policy, lease) = sharing();
    policy
        .revoke_share(App::Atlas, App::Notes, DataClass::Text, 1)
        .unwrap();
    assert_eq!(
        policy.authorize_share(App::Atlas, &lease, App::Notes, DataClass::Text, 1),
        Err(Reason::ShareNotGranted)
    );
    policy
        .grant_share(App::Atlas, App::Notes, DataClass::Text, 10, 2)
        .unwrap();
    assert_eq!(
        policy.authorize_share(App::Atlas, &lease, App::Notes, DataClass::Text, 10),
        Err(Reason::ShareNotGranted)
    );
}

#[test]
fn ring_buffer_reports_loss_and_preserves_newest_order() {
    let mut policy = running();
    for now in 0..200 {
        let _ = policy.open(App::Atlas, Resource::Microphone, now);
    }
    let log = policy.audit();
    assert_eq!(log.len(), AUDIT_CAPACITY);
    assert_eq!(log.overwritten(), 74); // unlock + foreground + 200 refusals
    assert_eq!(log.newest(0).unwrap().time, 199);
    assert_eq!(log.newest(127).unwrap().time, 72);
    assert_eq!(log.newest(128), None);
    assert!(log.newest(0).unwrap().sequence > log.newest(1).unwrap().sequence);
}

#[test]
fn audit_records_exact_rule_and_sharing_expiry_without_payload() {
    let mut policy = running();
    let rule = Rule::new(Mode::Foreground, Some(30));
    policy
        .set_rule(App::Atlas, Resource::LocationPrecise, rule, 0)
        .unwrap();
    assert_eq!(
        policy.audit().newest(0).unwrap().kind,
        EventKind::RuleChanged(rule)
    );
    policy
        .grant_share(App::Atlas, App::Notes, DataClass::Location, 20, 0)
        .unwrap();
    let event = policy.audit().newest(0).unwrap();
    assert_eq!(event.kind, EventKind::ShareGranted { expires_at: 20 });
    assert_eq!(event.recipient, Some(App::Notes));
    assert_eq!(event.data_class, Some(DataClass::Location));
}

#[test]
fn full_share_table_fails_without_eviction_and_reclaims_expired_entries() {
    let mut policy = running();
    let mut added = 0;
    for sender in App::ALL {
        for recipient in App::ALL {
            if sender != recipient {
                for class in [
                    DataClass::Text,
                    DataClass::Photo,
                    DataClass::Location,
                    DataClass::Contact,
                ] {
                    let result = policy.grant_share(sender, recipient, class, 10, 0);
                    if added < SHARE_CAPACITY {
                        assert_eq!(result, Ok(()));
                    } else {
                        assert_eq!(result, Err(Reason::ShareTableFull));
                    }
                    added += 1;
                }
            }
        }
    }
    assert_eq!(
        policy.grant_share(App::Notes, App::Capture, DataClass::Photo, 30, 10),
        Ok(())
    );
}

#[test]
fn exhaustive_short_action_sequences_never_reuse_revoked_handles() {
    // Explore all pairs of transition classes, including transitions back to an allowed state.
    for first in 0..4 {
        for second in 0..4 {
            let mut policy = running();
            grant(&mut policy, App::Atlas, Resource::Microphone, Mode::Always);
            let lease = policy.open(App::Atlas, Resource::Microphone, 0).unwrap();
            for (time, action) in [(1, first), (2, second)] {
                match action {
                    0 => {
                        policy.set_locked(true, time).unwrap();
                        policy.set_locked(false, time).unwrap();
                    }
                    1 => {
                        policy.set_kill(Resource::Microphone, true, time).unwrap();
                        policy.set_kill(Resource::Microphone, false, time).unwrap();
                    }
                    2 => {
                        policy.set_foreground(None, time).unwrap();
                        policy.set_foreground(Some(App::Atlas), time).unwrap();
                    }
                    _ => {
                        policy
                            .set_rule(
                                App::Atlas,
                                Resource::Microphone,
                                Rule::new(Mode::Always, Some(100)),
                                time,
                            )
                            .unwrap();
                    }
                }
                assert_eq!(
                    policy.authorize(App::Atlas, &lease, time),
                    Err(Reason::Revoked)
                );
            }
        }
    }
}
