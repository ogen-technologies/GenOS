use gen_app_contract::{
    AppError, AppId, Text,
    notifications::{Origin, application::Command, management::*},
};
use gen_runtime::notifications::Center;
fn request(c: &Center, command: gen_app_contract::notifications::management::Command) -> Request {
    Request {
        generation: 1,
        epoch: 0,
        revision: c.revision(),
        command,
    }
}
#[test]
fn publisher_registration_cannot_override_user_choices_and_retired_generations_never_return() {
    let a = AppId([4; 32]);
    let mut c = Center::default();
    c.application_command(
        a,
        &Command::Register {
            channel: 2,
            label: Text::literal("Progress"),
        },
        0,
    )
    .unwrap();
    let old = c.channel_generation(a, 2);
    assert!(old > 0);
    let key = c.preferences().channels[0].as_ref().unwrap().key;
    let muted = Policy {
        enabled: false,
        banner: false,
        sound: true,
        vibration: true,
        on_lock: false,
    };
    c.manage(
        request(
            &c,
            gen_app_contract::notifications::management::Command::SetPolicy(key, muted),
        ),
        2,
    )
    .unwrap();
    c.application_command(
        a,
        &Command::Subscribe {
            channel: 2,
            enabled: false,
        },
        1,
    )
    .unwrap();
    c.application_command(
        a,
        &Command::Register {
            channel: 2,
            label: Text::literal("Renamed"),
        },
        1,
    )
    .unwrap();
    c.application_command(
        a,
        &Command::Subscribe {
            channel: 2,
            enabled: true,
        },
        1,
    )
    .unwrap();
    assert_eq!(c.preferences().channels[0].as_ref().unwrap().policy, muted);
    let publish = |generation, sequence| Command::PublishRegistered {
        channel: 2,
        generation,
        sequence,
        title: Text::literal("Private"),
        body: Text::literal("Message"),
    };
    assert_eq!(
        c.application_command(a, &publish(old, 1), 1),
        Err(AppError::Denied)
    );
    c.manage(
        request(
            &c,
            gen_app_contract::notifications::management::Command::SetPolicy(key, Policy::DEFAULT),
        ),
        2,
    )
    .unwrap();
    c.application_command(a, &publish(old, 1), 1).unwrap();
    let token = c.project(true, 3).entries[0].as_ref().unwrap().token;
    c.manage(
        request(
            &c,
            gen_app_contract::notifications::management::Command::Dismiss(token),
        ),
        3,
    )
    .unwrap();
    assert!(!c.application_command(a, &publish(old, 1), 1).unwrap());
    c.forget_application(a).unwrap();
    c.application_command(
        a,
        &Command::Register {
            channel: 2,
            label: Text::literal("Reinstalled"),
        },
        2,
    )
    .unwrap();
    assert!(c.channel_generation(a, 2) > old);
    assert_eq!(
        c.application_command(a, &publish(old, 2), 2),
        Err(AppError::StaleInstance)
    );
    let p = c.preferences();
    let channel = p.channels[0].as_ref().unwrap();
    assert_eq!(channel.policy, Policy::DEFAULT);
    let reopened = Center::decode(&c.encode().unwrap()).unwrap();
    assert_eq!(reopened.channel_generation(a, 2), channel.key.generation);
    assert_eq!(
        c.manage(
            request(
                &c,
                gen_app_contract::notifications::management::Command::Clear(Origin::Application)
            ),
            3
        ),
        Ok(false)
    );
}
#[test]
fn focus_lock_and_policy_survive_reopen_without_private_route_or_alert() {
    let a = AppId([5; 32]);
    let mut c = Center::default();
    c.application_command(
        a,
        &Command::Register {
            channel: 1,
            label: Text::literal("Inbox"),
        },
        0,
    )
    .unwrap();
    let key = c.preferences().channels[0].as_ref().unwrap().key;
    let publish = Command::PublishRegistered {
        channel: 1,
        generation: key.generation,
        sequence: 1,
        title: Text::literal("private"),
        body: Text::literal("body"),
    };
    c.application_command(a, &publish, 1).unwrap();
    assert!(c.project(true, 2).alert.is_some());
    let policy = Policy {
        on_lock: false,
        ..Policy::DEFAULT
    };
    c.manage(
        request(
            &c,
            gen_app_contract::notifications::management::Command::SetPolicy(key, policy),
        ),
        2,
    )
    .unwrap();
    assert!(c.project(false, 2).entries.iter().all(Option::is_none));
    c.manage(
        request(
            &c,
            gen_app_contract::notifications::management::Command::Focus(true),
        ),
        2,
    )
    .unwrap();
    c.manage(
        request(
            &c,
            gen_app_contract::notifications::management::Command::Push(true),
        ),
        2,
    )
    .unwrap();
    let c = Center::decode(&c.encode().unwrap()).unwrap();
    assert!(c.focused() && c.push_enabled());
    assert!(c.project(true, 2).alert.is_none());
}

#[test]
fn system_policy_is_independent_durable_and_revalidated_on_activation() {
    use gen_app_contract::notifications::{Entry, Target, Token};
    let mut c = Center::default();
    c.publish(
        Entry {
            token: Token {
                id: 0,
                revision: 0,
                security_epoch: 0,
            },
            source: AppId::Settings,
            target: Target::System { code: 1 },
            count: 1,
            at: 1,
            pinned: false,
            private: true,
            title: Text::literal("Battery"),
            body: Text::literal("Power changed"),
        },
        1,
    )
    .unwrap();
    let token = c.project(true, 2).entries[0].as_ref().unwrap().token;
    let policy = Policy {
        enabled: false,
        banner: false,
        sound: false,
        vibration: false,
        on_lock: false,
    };
    c.manage(
        request(
            &c,
            gen_app_contract::notifications::management::Command::SystemPolicy(policy),
        ),
        2,
    )
    .unwrap();
    assert_eq!(c.activate(token, 2, true), Err(AppError::Denied));
    assert!(c.project(true, 2).entries.iter().all(Option::is_none));
    let app = AppId([8; 32]);
    c.application_command(
        app,
        &Command::Register {
            channel: 1,
            label: Text::literal("Independent"),
        },
        1,
    )
    .unwrap();
    c.application_command(
        app,
        &Command::PublishRegistered {
            channel: 1,
            generation: c.channel_generation(app, 1),
            sequence: 1,
            title: Text::literal("App update"),
            body: Text::EMPTY,
        },
        1,
    )
    .unwrap();
    let c = Center::decode(&c.encode().unwrap()).unwrap();
    assert_eq!(c.preferences().system_policy, policy);
    assert_eq!(c.project(true, 2).entries.iter().flatten().count(), 1);
    assert_eq!(
        c.project(true, 2).entries[0].as_ref().unwrap().origin(),
        Origin::Application
    );
}

#[test]
fn all_channel_installation_bindings_fit_the_existing_persistence_budget() {
    let mut center = Center::default();
    for app in 1..=4 {
        let owner = AppId([app; 32]);
        for channel in 1..=4 {
            center
                .application_command(
                    owner,
                    &Command::Register {
                        channel,
                        label: Text::new(&"c".repeat(48)).unwrap(),
                    },
                    1,
                )
                .unwrap();
            center
                .application_command(
                    owner,
                    &Command::PublishRegistered {
                        channel,
                        generation: center.channel_generation(owner, channel),
                        sequence: 1,
                        title: Text::new(&"t".repeat(64)).unwrap(),
                        body: Text::new(&"b".repeat(160)).unwrap(),
                    },
                    1,
                )
                .unwrap();
        }
    }
    for code in 1..=16 {
        center
            .publish_system(code, &"s".repeat(64), &"b".repeat(160), 1)
            .unwrap();
    }
    assert_eq!(center.project(true, 1).entries.iter().flatten().count(), 32);
    assert_eq!(center.preferences().channels.iter().flatten().count(), 16);
    let encoded = center.encode().unwrap();
    assert_eq!(encoded.len(), 11_698);
    assert!(encoded.len() <= gen_runtime::notifications::MAX_ENCODED);
    assert_eq!(&encoded[..5], b"OGNC\x04");
    let reopened = Center::decode(&encoded).unwrap();
    assert_eq!(reopened.revision(), center.revision());
    assert_eq!(
        reopened.project(true, 1).entries.iter().flatten().count(),
        32
    );
    for owner in 1..=4 {
        for channel in 1..=4 {
            assert_eq!(
                reopened.channel_generation(AppId([owner; 32]), channel),
                center.channel_generation(AppId([owner; 32]), channel)
            );
        }
    }
}
