use gen_app_contract::{AppError, AppId, Text, notifications::*};
use gen_runtime::notifications::Center;

fn entry(conversation: u64, pinned: bool) -> Entry {
    Entry {
        token: Token {
            id: 999,
            revision: 999,
            security_epoch: 999,
        },
        source: AppId::Messages,
        target: Target::Conversation {
            subscription: 1,
            conversation,
        },
        count: 42,
        at: 10,
        pinned,
        private: true,
        title: Text::literal("Private contact"),
        body: Text::literal("Private message"),
    }
}

#[test]
fn delivery_is_idempotent_grouped_and_old_actions_are_revoked() {
    let mut center = Center::default();
    assert!(center.publish(entry(3, false), 10).unwrap());
    let old = center.project(true, 7).entries[0].as_ref().unwrap().token;
    assert!(!center.publish(entry(3, false), 10).unwrap());
    assert!(!center.publish(entry(3, false), 9).unwrap());
    assert!(center.publish(entry(3, false), 12).unwrap());
    let next = center.project(true, 7);
    let record = next.entries[0].as_ref().unwrap();
    assert_eq!(record.count, 2);
    assert_eq!(record.token.id, old.id);
    assert_eq!(center.activate(old, 7, true), Err(AppError::StaleInstance));
    assert_eq!(
        center.activate(record.token, 8, true),
        Err(AppError::StaleInstance)
    );
    assert_eq!(
        center.activate(record.token, 7, false),
        Ok(Activation::Authenticate(record.target))
    );
    center.dismiss(record.token, 7).unwrap();
    assert!(center.project(true, 7).entries.iter().all(Option::is_none));
}

#[test]
fn locked_projection_and_redaction_never_restore_private_text() {
    let mut center = Center::default();
    center.publish(entry(1, false), 1).unwrap();
    let locked = center.project(false, 2);
    let record = locked.entries[0].as_ref().unwrap();
    assert_eq!(record.title.as_str(), "Notification système");
    assert!(record.body.is_empty());
    assert!(!record.private);
    assert_eq!(record.origin(), Origin::System);
    assert_eq!(
        record.target,
        Target::Summary {
            origin: Origin::System
        }
    );
    assert!(!record.target.valid());
    let encoded = center.encode().unwrap();
    center.redact();
    let reopened_without_vault = center.project(true, 3);
    let summary = reopened_without_vault.entries[0].as_ref().unwrap();
    assert!(summary.body.is_empty());
    assert_eq!(
        center.activate(summary.token, 3, false),
        Err(AppError::Locked)
    );
    assert_eq!(
        center.activate(summary.token, 3, true),
        Err(AppError::Locked)
    );
    assert_eq!(center.encode(), Err(AppError::Locked));
    assert_eq!(
        Center::default().publish(summary.clone(), 1),
        Err(AppError::Invalid)
    );
    let reloaded = Center::decode(&encoded).unwrap();
    let authorized = reloaded.project(true, 4);
    let entry = authorized.entries[0].as_ref().unwrap();
    assert_eq!(
        entry.target,
        Target::Conversation {
            subscription: 1,
            conversation: 1
        }
    );
    assert_eq!(entry.origin(), Origin::System);
    assert_eq!(
        reloaded.activate(summary.token, 4, true),
        Err(AppError::StaleInstance)
    );
    assert_eq!(
        reloaded.activate(entry.token, 4, true),
        Ok(Activation::Open(entry.target))
    );
}

#[test]
fn privacy_switches_filter_an_already_loaded_center() {
    let mut center = Center::default();
    center.publish(entry(1, false), 1).unwrap();
    let mut call = entry(2, false);
    call.source = AppId::Phone;
    call.target = Target::CallHistory {
        subscription: 1,
        entry: 2,
    };
    center.publish(call, 1).unwrap();
    assert!(
        center
            .project_allowed(true, 3, false, false)
            .entries
            .iter()
            .all(Option::is_none)
    );
    let view = center.project_allowed(true, 3, true, false);
    assert_eq!(view.entries.iter().flatten().count(), 1);
    assert!(matches!(
        view.entries[0].as_ref().unwrap().target,
        Target::Conversation { .. }
    ));
    assert_eq!(
        center
            .project_allowed(true, 4, true, true)
            .entries
            .iter()
            .flatten()
            .count(),
        2
    );
}

#[test]
fn current_calls_are_pinned_and_open_only_the_public_surface_while_locked() {
    let mut center = Center::default();
    let mut call = entry(1, true);
    call.target = Target::Call {
        subscription: 2,
        call: 10,
    };
    call.source = AppId::Phone;
    center.publish(call, 1).unwrap();
    let projection = center.project(false, 3);
    let token = projection.entries[0].as_ref().unwrap().token;
    assert_eq!(
        center.activate(token, 3, false),
        Ok(Activation::PublicCall {
            subscription: 2,
            call: 10
        })
    );
    assert_eq!(center.dismiss(token, 3), Err(AppError::Denied));
}

#[test]
fn capacity_never_evicts_current_calls_and_reuses_old_unpinned_slot() {
    let mut center = Center::default();
    for id in 1..=CAPACITY as u64 {
        center.publish(entry(id, true), 1).unwrap();
    }
    assert_eq!(center.publish(entry(40, false), 1), Err(AppError::Capacity));
    center.publish(entry(1, false), 2).unwrap();
    center.publish(entry(40, false), 1).unwrap();
    let view = center.project(false, 1);
    assert_eq!(view.entries.iter().flatten().count(), CAPACITY);
    assert!(
        view.entries
            .iter()
            .flatten()
            .any(|e| e.source == AppId::Messages
                && e.target
                    == Target::Summary {
                        origin: Origin::System
                    }
                && !e.private)
    );
}

#[test]
fn durable_encoding_validates_every_truncation_and_keeps_identity() {
    let mut center = Center::default();
    center.publish(entry(1, false), 12).unwrap();
    center.publish(entry(2, false), 13).unwrap();
    let encoded = center.encode().unwrap();
    for end in 0..encoded.len() {
        assert!(
            Center::decode(&encoded[..end]).is_err(),
            "accepted truncation {end}"
        );
    }
    let decoded = Center::decode(&encoded).unwrap();
    assert!(decoded.project(true, 4).entries == center.project(true, 4).entries);
    let mut trailing = encoded.to_vec();
    trailing.push(0);
    assert!(Center::decode(&trailing).is_err());
    let mut invalid = encoded.to_vec();
    invalid[21] = 33;
    assert!(Center::decode(&invalid).is_err());
}
