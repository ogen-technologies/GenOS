use gen_app_contract::{
    AppError, AppId, Text,
    notifications::{Entry, Origin, Target, Token, application::*},
};
#[test]
fn command_wire_has_no_source_or_system_route_and_rejects_every_truncation() {
    let commands = [
        Command::Subscribe {
            channel: 3,
            enabled: true,
        },
        Command::Subscribe {
            channel: 3,
            enabled: false,
        },
        Command::Publish {
            channel: 3,
            sequence: 99,
            title: Text::literal("An update"),
            body: Text::literal("Private preview"),
        },
    ];
    for command in commands {
        let mut out = [0; WIRE_BYTES];
        let n = command.encode(&mut out).unwrap();
        assert!(Command::decode(&out[..n]).unwrap() == command);
        for cut in 0..n {
            assert!(Command::decode(&out[..cut]).is_err());
        }
        let mut trailing = out[..n].to_vec();
        trailing.push(0);
        assert!(Command::decode(&trailing).is_err());
        out[6..8].fill(0);
        assert!(Command::decode(&out[..n]).is_err());
    }
    let command = Command::Publish {
        channel: 2,
        sequence: 1,
        title: Text::literal("safe"),
        body: Text::literal("secret"),
    };
    let mut out = [0; WIRE_BYTES];
    let n = command.encode(&mut out).unwrap();
    out[18] = 0;
    assert!(Command::decode(&out[..n]).is_err());
    assert!(
        Command::Subscribe {
            channel: 0,
            enabled: true
        }
        .encode(&mut out)
        .is_err()
    );
    assert!(
        Command::Publish {
            channel: 1,
            sequence: 0,
            title: Text::literal("x"),
            body: Text::EMPTY
        }
        .encode(&mut out)
        .is_err()
    );
    assert!(matches!(command.encode(&mut []), Err(AppError::Capacity)));
}
#[test]
fn lock_summary_erases_private_text_and_journal_routes_without_losing_origin() {
    for (target, origin) in [
        (
            Target::Conversation {
                subscription: 9234,
                conversation: 4567,
            },
            Origin::System,
        ),
        (
            Target::Call {
                subscription: 9234,
                call: 4567,
            },
            Origin::System,
        ),
        (
            Target::CallHistory {
                subscription: 9234,
                entry: 4567,
            },
            Origin::System,
        ),
        (Target::System { code: 34 }, Origin::System),
        (
            Target::Application {
                application: AppId::Messages,
                channel: 4,
            },
            Origin::Application,
        ),
    ] {
        let mut entry = Entry {
            token: Token {
                id: 1,
                revision: 2,
                security_epoch: 3,
            },
            source: AppId::Messages,
            target,
            count: 3,
            at: 4,
            pinned: false,
            private: true,
            title: Text::literal("Alice"),
            body: Text::literal("Sensitive content"),
        };
        assert_eq!(entry.origin(), origin);
        entry.redact();
        assert!(!entry.private);
        assert!(entry.body.is_empty());
        assert_eq!(entry.origin(), origin);
        assert_eq!(entry.target, Target::Summary { origin });
        assert!(
            !entry.target.valid(),
            "a summary is never an actionable route"
        );
        assert_eq!(entry.count, 3);
        assert_eq!(entry.title.as_str(), entry.target.public_title());
        let once = entry.clone();
        entry.redact();
        assert!(
            entry == once,
            "repeated lock acknowledgements are idempotent"
        );
    }
    // OGNP/2 adds the installation generation to the same bounded payload;
    // the wire buffer stays 250 bytes and the queued Rust enum adds 8 bytes.
    assert!(core::mem::size_of::<Command>() <= 264);
    assert!(core::mem::size_of::<Target>() <= 40);
    assert!(core::mem::size_of::<Entry>() <= 352);
}

#[test]
fn registered_wire_and_durable_receipts_are_bounded_versioned_and_strict() {
    use gen_app_contract::notifications::management::{MAX_GENERATION, Receipt};
    for command in [
        Command::Register {
            channel: 7,
            label: Text::literal("Inbox"),
        },
        Command::PublishRegistered {
            channel: 7,
            generation: MAX_GENERATION,
            sequence: u64::MAX,
            title: Text::literal("Update"),
            body: Text::literal("body"),
        },
        Command::Status { ticket: 1 },
    ] {
        let mut out = [0; WIRE_BYTES];
        let n = command.encode(&mut out).unwrap();
        assert!(n <= 250);
        assert_eq!(out[4], 2);
        assert!(Command::decode(&out[..n]).unwrap() == command);
        for cut in 0..n {
            assert!(Command::decode(&out[..cut]).is_err());
        }
        let mut tail = out[..n].to_vec();
        tail.push(0);
        assert!(Command::decode(&tail).is_err());
        out[4] = 1;
        assert!(Command::decode(&out[..n]).is_err());
    }
    for receipt in [
        Receipt::Queued,
        Receipt::Committed {
            generation: MAX_GENERATION,
        },
        Receipt::Unchanged { generation: 0 },
        Receipt::Rejected(AppError::AccountRequired),
        Receipt::Rejected(AppError::Storage),
    ] {
        assert_eq!(Receipt::decode(receipt.encode()), Some(receipt));
        assert!(receipt.encode() <= i64::MAX as u64);
    }
    assert_eq!(Receipt::decode(0), None);
    assert_eq!(Receipt::decode((1 << 56) | 1), None);
    assert_eq!(Receipt::decode((4 << 56) | 15), None);
    let mut out = [0; WIRE_BYTES];
    assert!(Command::Status { ticket: 0 }.encode(&mut out).is_err());
    assert!(
        Command::PublishRegistered {
            channel: 1,
            generation: MAX_GENERATION + 1,
            sequence: 1,
            title: Text::literal("x"),
            body: Text::EMPTY
        }
        .encode(&mut out)
        .is_err()
    );
}
