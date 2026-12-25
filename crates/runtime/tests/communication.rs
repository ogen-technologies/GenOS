use gen_app_contract::{
    communication::{Command, ComposeTarget, ContactId},
    local_data::{BYTES, Record},
    *,
};
use gen_apps::ApplicationManager;
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::{
    Runtime,
    communication_store::{CallEvent, IncomingSms, State},
};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Disk(Vec<[u8; SECTOR_SIZE]>);
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_sector(&mut self, n: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *out = *self.0.get(n as usize).ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, n: u64, bytes: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *self.0.get_mut(n as usize).ok_or(DeviceError::Bounds)? = *bytes;
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }
}
static CHECKPOINTS: AtomicUsize = AtomicUsize::new(0);
fn revoke_after_read() -> bool {
    CHECKPOINTS.fetch_add(1, Ordering::SeqCst) == 0
}

#[test]
fn shared_records_are_owner_scoped_and_revoked_projections_cannot_write_or_leak() {
    let mut runtime = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .provision(
            &mut manager,
            &mut b"temporary hub fixture password".to_vec(),
            0,
        )
        .unwrap();
    runtime
        .bind_account(
            &mut manager,
            gen_system::account::VerifiedAccount {
                id: gen_system::account::AccountId([42; 32]),
            },
            0,
        )
        .unwrap();
    let contacts = manager.launch(AppId::Contacts, 1).unwrap();
    let mut record = Record::empty();
    record.contacts[0] = [Text::literal("Ada"), Text::literal("+33123456789")];
    let mut bytes = [0; BYTES];
    let n = record.encode(4, &mut bytes).unwrap();
    runtime
        .write_private(&manager, contacts, 0, &bytes[..n])
        .unwrap();
    let notes = manager.launch(AppId::Notes, 2).unwrap();
    assert_eq!(
        runtime.read_private(&manager, notes, 0),
        Err(AppError::NotFound)
    );
    let projection = runtime.communication(&manager, Command::Refresh).unwrap();
    let ada = projection.contacts[0].unwrap();
    assert_eq!((ada.id, ada.name.as_str()), (1, "Ada"));
    assert!(projection.draft.is_empty());
    for target in [ComposeTarget::Phone, ComposeTarget::Message] {
        let prepared = runtime
            .communication(
                &manager,
                Command::PrepareContact {
                    id: ContactId::new(ada.id).unwrap(),
                    target,
                },
            )
            .unwrap()
            .prepared
            .unwrap();
        assert_eq!(prepared.number.as_str(), "+33123456789");
        assert_eq!(prepared.target, target);
    }
    assert_eq!(
        runtime.communication(
            &manager,
            Command::PrepareContact {
                id: ContactId::new(99).unwrap(),
                target: ComposeTarget::Phone,
            }
        ),
        Err(AppError::NotFound)
    );
    let result = runtime.communication(
        &manager,
        Command::Favorite {
            id: 1,
            favorite: true,
        },
    );
    assert!(result.unwrap().contacts[0].unwrap().favorite);
    let persisted = runtime.read_private(&manager, contacts, 0).unwrap();
    assert_eq!(Record::decode(4, &persisted).unwrap().favorites, 1);
    runtime
        .set_kill(&mut manager, Resource::Contacts, true, 3)
        .unwrap();
    assert!(
        runtime
            .communication(&manager, Command::Refresh)
            .unwrap()
            .contacts
            .iter()
            .all(Option::is_none)
    );
    assert!(matches!(
        runtime.communication(
            &manager,
            Command::Favorite {
                id: 1,
                favorite: true
            }
        ),
        Err(AppError::Denied)
    ));
    assert_eq!(
        runtime.communication(
            &manager,
            Command::PrepareContact {
                id: ContactId::new(ada.id).unwrap(),
                target: ComposeTarget::Phone,
            }
        ),
        Err(AppError::Denied)
    );
    runtime
        .set_kill(&mut manager, Resource::Contacts, false, 4)
        .unwrap();
    runtime.set_operation_probe(revoke_after_read);
    CHECKPOINTS.store(0, Ordering::SeqCst);
    assert_eq!(
        runtime.communication(
            &manager,
            Command::PrepareContact {
                id: ContactId::new(ada.id).unwrap(),
                target: ComposeTarget::Phone,
            }
        ),
        Err(AppError::StaleInstance)
    );
    CHECKPOINTS.store(0, Ordering::SeqCst);
    assert!(matches!(
        runtime.communication(
            &manager,
            Command::Favorite {
                id: 1,
                favorite: false
            }
        ),
        Err(AppError::StaleInstance)
    ));
    runtime.set_operation_probe(|| true);
    let persisted = runtime.read_private(&manager, contacts, 0).unwrap();
    assert_eq!(
        Record::decode(4, &persisted).unwrap().favorites,
        1,
        "revoked operation cannot commit"
    );
    runtime.sign_out(&mut manager, 5).unwrap();
    assert!(
        runtime
            .communication(&manager, Command::Refresh)
            .unwrap()
            .contacts
            .iter()
            .all(Option::is_none)
    );
    assert!(matches!(
        runtime.communication(
            &manager,
            Command::Favorite {
                id: 1,
                favorite: true
            }
        ),
        Err(AppError::NotFound)
    ));
    // Signing out returns to a separate persistent local profile. Contacts do
    // not require a cloud account, and never merge implicitly with its records.
    let local = manager.launch(AppId::Contacts, 5).unwrap();
    record.contacts[0] = [Text::literal("Local"), Text::literal("123")];
    let n = record.encode(4, &mut bytes).unwrap();
    runtime
        .write_private(&manager, local, 0, &bytes[..n])
        .unwrap();
    assert!(
        runtime
            .communication(
                &manager,
                Command::Favorite {
                    id: 1,
                    favorite: true
                }
            )
            .unwrap()
            .contacts[0]
            .unwrap()
            .favorite
    );
    assert_eq!(
        Record::decode(4, &runtime.read_private(&manager, local, 0).unwrap())
            .unwrap()
            .favorites,
        1
    );
    // The historical ephemeral path remains an explicit choice and cannot
    // advertise persistent favorites.
    runtime.begin_temporary_session(&mut manager, 6).unwrap();
    assert!(matches!(
        runtime.communication(
            &manager,
            Command::Favorite {
                id: 1,
                favorite: true
            }
        ),
        Err(AppError::AccountRequired)
    ));
    runtime.lock(&mut manager, 7).unwrap();
    assert!(matches!(
        runtime.communication(&manager, Command::Refresh),
        Err(AppError::Locked)
    ));
}

fn history_fixture() -> (Runtime<Disk>, ApplicationManager) {
    let mut runtime = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .provision(
            &mut manager,
            &mut b"communication history fixture".to_vec(),
            0,
        )
        .unwrap();
    (runtime, manager)
}
fn outgoing(runtime: &mut Runtime<Disk>, index: u8) -> gen_runtime::communication_store::JournalId {
    runtime
        .save_outgoing_intent(
            AppId::Messages,
            &telephony_request::Request::Sms {
                number: Text::new(&format!("123{index}")).unwrap(),
                text: Text::new(&format!("message {index}")).unwrap(),
            },
        )
        .unwrap()
}
fn page(
    runtime: &mut Runtime<Disk>,
    manager: &ApplicationManager,
    filter: communication::HistoryFilter,
    cursor: Option<communication::HistoryCursor>,
) -> communication::HistoryPage {
    runtime
        .communication(manager, Command::History { filter, cursor })
        .unwrap()
        .history
        .take()
        .unwrap()
}
#[test]
fn history_fills_eight_filtered_entries_and_binds_cursor_to_scope_revision_and_filter() {
    use communication::{CallFilter, HistoryCursor, HistoryFilter, HistoryKind, HistoryState};
    let (mut runtime, manager) = history_fixture();
    let mut sms = Vec::new();
    for i in 0..16u8 {
        if i % 3 == 0 {
            runtime
                .save_call_event(CallEvent {
                    subscription: 1,
                    event_identity: [i + 1; 32],
                    number: "555",
                    state: if i % 2 == 0 {
                        State::Missed
                    } else {
                        State::Ended
                    },
                    at: i.into(),
                })
                .unwrap();
        } else {
            sms.push(outgoing(&mut runtime, i).value());
        }
    }
    let first = page(&mut runtime, &manager, HistoryFilter::Messages, None);
    assert_eq!(first.entries.iter().flatten().count(), 8);
    assert!(first.valid());
    let cursor = first.next.unwrap();
    let mut ids = Vec::new();
    let mut current = first;
    loop {
        for entry in current.entries.iter().flatten() {
            assert_eq!(entry.kind, HistoryKind::OutgoingSms);
            assert_eq!(entry.state, HistoryState::Unknown);
            assert!(!entry.partial);
            ids.push(entry.id.value);
        }
        let Some(next) = current.next else {
            break;
        };
        current = page(&mut runtime, &manager, HistoryFilter::Messages, Some(next));
        assert!(current.valid());
        assert!(current.entries.iter().flatten().count() <= 8);
    }
    sms.reverse();
    assert_eq!(ids, sms);
    assert_eq!(current.entries.iter().flatten().count(), 2);
    assert_eq!(
        runtime.communication(
            &manager,
            Command::History {
                filter: HistoryFilter::Calls(CallFilter::All),
                cursor: Some(cursor)
            }
        ),
        Err(AppError::Invalid)
    );
    let mut altered = cursor.as_bytes();
    altered[55] = 1;
    assert_eq!(HistoryCursor::from_service(altered), None);
    let mut altered = cursor.as_bytes();
    altered[0] ^= 1;
    assert_eq!(
        runtime.communication(
            &manager,
            Command::History {
                filter: HistoryFilter::Messages,
                cursor: Some(HistoryCursor::from_service(altered).unwrap())
            }
        ),
        Err(AppError::StaleInstance)
    );
    let missed = page(
        &mut runtime,
        &manager,
        HistoryFilter::Calls(CallFilter::Missed),
        None,
    );
    assert_eq!(missed.entries.iter().flatten().count(), 3);
    assert!(missed.next.is_none());
    assert!(
        missed
            .entries
            .iter()
            .flatten()
            .all(|e| e.state == HistoryState::Missed)
    );
    let id = missed.entries[0].as_ref().unwrap().id;
    let mut detail = runtime
        .communication(
            &manager,
            Command::OpenHistory {
                id,
                filter: HistoryFilter::Calls(CallFilter::Missed),
            },
        )
        .unwrap();
    let detail = detail.history.take().unwrap();
    assert!(detail.detail);
    assert!(detail.next.is_none());
    assert_eq!(detail.entries.iter().flatten().count(), 1);
    assert_eq!(detail.entries[0].as_ref().unwrap().id, id);
    assert_eq!(
        runtime.communication(
            &manager,
            Command::OpenHistory {
                id,
                filter: HistoryFilter::Messages
            }
        ),
        Err(AppError::NotFound)
    );
    outgoing(&mut runtime, 99);
    assert_eq!(
        runtime.communication(
            &manager,
            Command::History {
                filter: HistoryFilter::Messages,
                cursor: Some(cursor)
            }
        ),
        Err(AppError::StaleInstance)
    );
}
fn delivered_tpdu(text: &str, concat: Option<gen_telephony::sms::Concatenation>) -> Vec<u8> {
    use gen_telephony::sms;
    let pdu = sms::encode_submit(
        "+12345",
        text,
        sms::SubmitOptions {
            concatenation: concat,
            ..Default::default()
        },
    )
    .unwrap();
    let p = pdu.as_bytes();
    let address = 2 + (p[2] as usize).div_ceil(2);
    let mut result = vec![p[0] & 0x40];
    result.extend_from_slice(&p[2..2 + address]);
    result.extend_from_slice(&p[2 + address..4 + address]);
    result.extend_from_slice(&[0x62, 0x11, 0x51, 0x21, 0x43, 0x65, 0]);
    result.extend_from_slice(&p[4 + address..]);
    result
}
#[test]
fn incoming_partial_is_derived_from_validated_udh_and_paragraphs_keep_line_breaks() {
    use communication::{HistoryFilter, HistoryKind};
    use gen_telephony::sms::Concatenation;
    let (mut runtime, manager) = history_fixture();
    for (index, (text, concat)) in [
        ("hello\nsecond line", None),
        (
            "fragment",
            Some(Concatenation {
                reference: 1,
                total: 2,
                part: 1,
                wide: true,
            }),
        ),
        (
            "single",
            Some(Concatenation {
                reference: 2,
                total: 2,
                part: 1,
                wide: false,
            }),
        ),
        ("safe\u{202e}text", None),
    ]
    .into_iter()
    .enumerate()
    {
        let mut bytes = delivered_tpdu(text, concat);
        if index == 2 {
            // A legitimate UDH containing an unknown extension is not itself
            // proof of concatenation. Preserve its size/alignment, change IEI.
            let user_data = 1 + 2 + (bytes[1] as usize).div_ceil(2) + 2 + 7 + 1;
            bytes[user_data + 1] = 0x70;
        }
        runtime
            .save_received_sms(IncomingSms {
                subscription: 1,
                stable_sim: [1; 32],
                modem_identity: [2; 32],
                tpdu: &bytes,
                origin: "+12345",
                text,
                at: index as u64,
            })
            .unwrap();
    }
    let conversations = page(&mut runtime, &manager, HistoryFilter::Messages, None);
    assert_eq!(
        conversations.entries.iter().flatten().count(),
        1,
        "the list groups this correspondent and SIM into one conversation"
    );
    let anchor = conversations.entries[0].as_ref().unwrap().id;
    let messages = runtime
        .communication(&manager, Command::OpenConversation { anchor })
        .unwrap()
        .history
        .take()
        .unwrap();
    assert_eq!(messages.conversation, Some(anchor));
    let entries = messages.entries.iter().flatten().collect::<Vec<_>>();
    assert_eq!(entries.len(), 4);
    assert!(entries.iter().all(|e| e.kind == HistoryKind::IncomingSms));
    assert_eq!(
        entries.iter().map(|e| e.partial).collect::<Vec<_>>(),
        [false, false, true, false]
    );
    assert_eq!(entries[0].text.as_str(), "safe text");
    assert_eq!(entries[3].text.as_str(), "hello\nsecond line");
    runtime
        .save_received_sms(IncomingSms {
            subscription: 1,
            stable_sim: [1; 32],
            modem_identity: [2; 32],
            tpdu: b"invalid TPDU",
            origin: "+12345",
            text: "unvalidated",
            at: 4,
        })
        .unwrap();
    assert_eq!(
        runtime.communication(
            &manager,
            Command::History {
                filter: HistoryFilter::Messages,
                cursor: None
            }
        ),
        Err(AppError::Invalid)
    );
    assert_eq!(
        runtime.communication(&manager, Command::OpenConversation { anchor }),
        Err(AppError::Invalid),
        "opening a valid anchor must still reject malformed later TPDU content"
    );
}
#[test]
fn history_permissions_also_hide_related_drafts_without_affecting_other_tabs() {
    use communication::{CallFilter, HistoryFilter};
    let (mut runtime, mut manager) = history_fixture();
    for (owner, kind) in [(AppId::Messages, 5), (AppId::Phone, 3)] {
        let instance = manager.launch(owner, 1).unwrap();
        let mut record = Record::empty();
        record.draft = [
            Text::literal("123"),
            if owner == AppId::Phone {
                Text::literal("123456")
            } else {
                Text::literal("private draft")
            },
        ];
        let mut bytes = [0; BYTES];
        let n = record.encode(kind, &mut bytes).unwrap();
        runtime
            .write_private(&manager, instance, 0, &bytes[..n])
            .unwrap();
    }
    let all = runtime.communication(&manager, Command::Refresh).unwrap();
    assert!(!all.draft.is_empty());
    assert!(!all.dial.is_empty());
    runtime
        .set_kill(&mut manager, Resource::MessagesRead, true, 2)
        .unwrap();
    assert_eq!(
        runtime.communication(
            &manager,
            Command::History {
                filter: HistoryFilter::Messages,
                cursor: None
            }
        ),
        Err(AppError::Denied)
    );
    let out = runtime.communication(&manager, Command::Refresh).unwrap();
    assert!(out.draft.is_empty());
    assert!(out.recipient.is_empty());
    assert!(!out.dial.is_empty());
    runtime
        .set_kill(&mut manager, Resource::CallHistory, true, 3)
        .unwrap();
    assert_eq!(
        runtime.communication(
            &manager,
            Command::History {
                filter: HistoryFilter::Calls(CallFilter::All),
                cursor: None
            }
        ),
        Err(AppError::Denied)
    );
    assert!(
        runtime
            .communication(&manager, Command::Refresh)
            .unwrap()
            .dial
            .is_empty()
    );
    runtime.lock(&mut manager, 4).unwrap();
    assert_eq!(
        runtime.communication(&manager, Command::Refresh),
        Err(AppError::Locked)
    );
}
static HISTORY_CHECKPOINTS: AtomicUsize = AtomicUsize::new(0);
static HISTORY_LIMIT: AtomicUsize = AtomicUsize::new(usize::MAX);
fn history_probe() -> bool {
    HISTORY_CHECKPOINTS.fetch_add(1, Ordering::SeqCst) < HISTORY_LIMIT.load(Ordering::SeqCst)
}
#[test]
fn historical_projection_is_cancelled_after_reads_and_old_scope_ids_cannot_reopen() {
    use communication::HistoryFilter;
    let (mut runtime, mut manager) = history_fixture();
    for i in 0..9 {
        outgoing(&mut runtime, i);
    }
    let initial = page(&mut runtime, &manager, HistoryFilter::Messages, None);
    let cursor = initial.next.unwrap();
    let id = initial.entries[0].as_ref().unwrap().id;
    runtime.set_operation_probe(history_probe);
    HISTORY_CHECKPOINTS.store(0, Ordering::SeqCst);
    HISTORY_LIMIT.store(usize::MAX, Ordering::SeqCst);
    page(&mut runtime, &manager, HistoryFilter::Messages, None);
    let checkpoints = HISTORY_CHECKPOINTS.load(Ordering::SeqCst);
    assert!(checkpoints > 3);
    HISTORY_CHECKPOINTS.store(0, Ordering::SeqCst);
    HISTORY_LIMIT.store(checkpoints - 1, Ordering::SeqCst);
    assert_eq!(
        runtime.communication(
            &manager,
            Command::History {
                filter: HistoryFilter::Messages,
                cursor: None
            }
        ),
        Err(AppError::StaleInstance)
    );
    runtime.set_operation_probe(|| true);
    runtime
        .bind_account(
            &mut manager,
            gen_system::account::VerifiedAccount {
                id: gen_system::account::AccountId([99; 32]),
            },
            5,
        )
        .unwrap();
    assert_eq!(
        runtime.communication(
            &manager,
            Command::History {
                filter: HistoryFilter::Messages,
                cursor: Some(cursor)
            }
        ),
        Err(AppError::StaleInstance)
    );
    assert_eq!(
        runtime.communication(
            &manager,
            Command::OpenHistory {
                id,
                filter: HistoryFilter::Messages
            }
        ),
        Err(AppError::StaleInstance)
    );
    assert!(
        page(&mut runtime, &manager, HistoryFilter::Messages, None)
            .entries
            .iter()
            .all(Option::is_none)
    );
}

#[test]
fn notification_identity_and_paginated_conversation_are_revalidated_against_scope_and_sim() {
    use communication::{HistoryFilter, HistoryId};
    use gen_app_contract::notifications::Target;
    use gen_runtime::communication_store::OutgoingContext;
    let (mut runtime, mut manager) = history_fixture();
    let mut ids = Vec::new();
    for i in 0..12u8 {
        let id = runtime
            .save_outgoing_intent_for(
                AppId::Messages,
                &telephony_request::Request::Sms {
                    number: Text::literal(if i == 11 { "999" } else { "+12345" }),
                    text: Text::new(&format!("line {i}")).unwrap(),
                },
                OutgoingContext {
                    subscription: if i == 10 { 2 } else { 1 },
                    stable_sim: if i == 10 { [2; 32] } else { [1; 32] },
                    modem_identity: [3; 32],
                    at: u64::from(i),
                },
            )
            .unwrap();
        if i < 10 {
            ids.push(id.value());
        }
    }
    let threads = page(&mut runtime, &manager, HistoryFilter::Messages, None);
    assert!(threads.valid());
    assert_eq!(
        threads.entries.iter().flatten().count(),
        3,
        "same SIM and normalized number form one conversation"
    );
    assert!(threads.next.is_none());
    assert_eq!(
        page(&mut runtime, &manager, HistoryFilter::Messages, None),
        threads,
        "warm index preserves the authenticated projection"
    );
    let target = Target::Conversation {
        subscription: 1,
        conversation: ids[0],
    };
    let mut p = runtime
        .communication(&manager, Command::OpenNotification(target))
        .unwrap()
        .history
        .take()
        .unwrap();
    assert!(p.valid());
    let anchor = p.conversation.unwrap();
    assert_eq!(anchor.value, ids[0]);
    assert_eq!(p.entries.iter().flatten().count(), 8);
    let next = p.next.unwrap();
    let mut seen = p
        .entries
        .iter()
        .flatten()
        .map(|e| e.id.value)
        .collect::<Vec<_>>();
    p = page(&mut runtime, &manager, HistoryFilter::Messages, Some(next));
    assert_eq!(p.conversation, Some(anchor));
    assert!(p.next.is_none());
    seen.extend(p.entries.iter().flatten().map(|e| e.id.value));
    ids.reverse();
    assert_eq!(seen, ids);
    assert_eq!(
        runtime.communication(
            &manager,
            Command::OpenNotification(Target::Conversation {
                subscription: 2,
                conversation: anchor.value
            })
        ),
        Err(AppError::NotFound)
    );
    let bad = HistoryId {
        scope: [9; 32],
        value: anchor.value,
    };
    assert_eq!(
        runtime.communication(&manager, Command::OpenConversation { anchor: bad }),
        Err(AppError::StaleInstance)
    );
    let mut altered = next.as_bytes();
    altered[0] ^= 1;
    assert_eq!(
        runtime.communication(
            &manager,
            Command::History {
                filter: HistoryFilter::Messages,
                cursor: Some(communication::HistoryCursor::from_service(altered).unwrap())
            }
        ),
        Err(AppError::StaleInstance)
    );
    runtime
        .set_kill(&mut manager, Resource::MessagesRead, true, 30)
        .unwrap();
    assert_eq!(
        runtime.communication(&manager, Command::OpenNotification(target)),
        Err(AppError::Denied)
    );
    runtime.lock(&mut manager, 31).unwrap();
    assert_eq!(
        runtime.communication(&manager, Command::OpenConversation { anchor }),
        Err(AppError::Locked)
    );
}
