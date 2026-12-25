use super::*;

#[test]
fn generation_exhaustion_refuses_access_instead_of_reusing_a_handle() {
    let mut policy = Policy::new();
    policy.set_locked(false, 0).unwrap();
    policy
        .set_rule(
            App::Atlas,
            Resource::Microphone,
            Rule::new(Mode::Always, None),
            0,
        )
        .unwrap();
    policy.slots[App::Atlas.index()][Resource::Microphone.index()].generation = u64::MAX;
    let lease = policy.open(App::Atlas, Resource::Microphone, 0).unwrap();
    let revision = policy.privacy_revision();
    assert_eq!(
        policy.set_rule(App::Atlas, Resource::Microphone, Rule::DENY, 0),
        Err(Reason::Exhausted)
    );
    assert_eq!(
        policy.authorize(App::Atlas, &lease, 0),
        Err(Reason::NoGrant)
    );
    assert_ne!(policy.privacy_revision(), revision);
    assert_eq!(
        policy.set_rule(
            App::Atlas,
            Resource::Microphone,
            Rule::new(Mode::Always, None),
            0
        ),
        Err(Reason::Exhausted)
    );
}

#[test]
fn epoch_exhaustion_closes_access_and_cannot_be_unlocked() {
    let mut policy = Policy::new();
    policy.set_locked(false, 0).unwrap();
    policy
        .set_rule(
            App::Atlas,
            Resource::Microphone,
            Rule::new(Mode::Always, None),
            0,
        )
        .unwrap();
    policy.epoch = u64::MAX;
    let lease = policy.open(App::Atlas, Resource::Microphone, 0).unwrap();
    let revision = policy.privacy_revision();
    assert_eq!(policy.set_locked(true, 0), Err(Reason::Exhausted));
    assert!(policy.locked());
    assert_ne!(policy.privacy_revision(), revision);
    assert_eq!(policy.set_locked(false, 0), Err(Reason::Exhausted));
    assert_eq!(
        policy.authorize(App::Atlas, &lease, 0),
        Err(Reason::KillSwitch)
    );
}

#[test]
fn privacy_exhaustion_covers_old_pixels_and_permanently_refuses_unlock() {
    let mut policy = Policy::new();
    policy.set_locked(false, 0).unwrap();
    policy.privacy_revision = u64::MAX;
    assert_eq!(policy.set_locked(true, 0), Err(Reason::Exhausted));
    assert_eq!(policy.privacy_revision(), 0);
    assert!(policy.locked());
    assert!(!policy.time_valid(0));
    assert_eq!(policy.set_locked(false, 0), Err(Reason::Exhausted));
    assert_eq!(
        policy.set_foreground(Some(App::Atlas), 0),
        Err(Reason::Exhausted)
    );
    assert_eq!(policy.privacy_revision(), 0);
}
