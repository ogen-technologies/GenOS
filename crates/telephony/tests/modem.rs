use gen_telephony::{
    modem::{AtBackend, Transport},
    *,
};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};
#[derive(Default)]
struct Wire {
    rx: VecDeque<u8>,
    tx: Vec<u8>,
    chunk: usize,
    quiesced: bool,
    fail: bool,
    recovery_supported: bool,
    recovery_ready: bool,
    recovery_epoch: Option<u64>,
}
#[derive(Clone)]
struct Channel(Rc<RefCell<Wire>>);
impl Transport for Channel {
    fn try_write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        let mut wire = self.0.borrow_mut();
        if wire.fail {
            return Err(Error::Unavailable);
        }
        let n = bytes.len().min(wire.chunk);
        wire.tx.extend_from_slice(&bytes[..n]);
        Ok(n)
    }
    fn try_read(&mut self, bytes: &mut [u8]) -> Result<usize, Error> {
        let mut wire = self.0.borrow_mut();
        let n = bytes.len().min(wire.rx.len()).min(wire.chunk);
        for byte in &mut bytes[..n] {
            *byte = wire.rx.pop_front().unwrap();
        }
        Ok(n)
    }
    fn quiesce(&mut self) -> Result<(), Error> {
        self.0.borrow_mut().quiesced = true;
        Ok(())
    }
    fn begin_reinitialize(&mut self, epoch: u64) -> Result<(), Error> {
        let mut wire = self.0.borrow_mut();
        if !wire.recovery_supported {
            return Err(Error::Unsupported);
        }
        assert!(wire.quiesced);
        wire.recovery_epoch = Some(epoch);
        Ok(())
    }
    fn poll_reinitialize(&mut self) -> Result<Option<gen_telephony::modem::Reinitialized>, Error> {
        let mut wire = self.0.borrow_mut();
        if !wire.recovery_ready {
            return Ok(None);
        }
        wire.rx.clear(); // simulated physical reset retires all old bytes
        wire.recovery_ready = false;
        Ok(Some(gen_telephony::modem::Reinitialized {
            descriptor: Some(SubscriptionDescriptor {
                kind: SimKind::Physical { slot: 0 },
                capabilities: Capabilities {
                    voice: true,
                    sms: true,
                    ..Default::default()
                },
            }),
            identity: Some(SubscriptionIdentity {
                stable_sim: [3; 32],
                modem_identity: [4; 32],
            }),
            direct_report_acknowledgement: Some(true),
        }))
    }
}
fn backend() -> (AtBackend<Channel>, Rc<RefCell<Wire>>, SubscriptionId) {
    let wire = Rc::new(RefCell::new(Wire {
        chunk: 64,
        ..Default::default()
    }));
    let id = SubscriptionId::from_raw(1).unwrap();
    (
        AtBackend::new(Channel(wire.clone()), id, 1).unwrap(),
        wire,
        id,
    )
}
fn ticket(id: SubscriptionId, n: u64) -> Ticket {
    Ticket {
        subscription: id,
        modem_epoch: 1,
        operation: OperationId::from_raw(n).unwrap(),
    }
}
fn feed(wire: &Rc<RefCell<Wire>>, bytes: &[u8]) {
    wire.borrow_mut().rx.extend(bytes);
}
fn tx(wire: &Rc<RefCell<Wire>>) -> Vec<u8> {
    std::mem::take(&mut wire.borrow_mut().tx)
}
fn drain(b: &mut AtBackend<Channel>) -> Vec<Event> {
    let mut events = Vec::new();
    for _ in 0..32 {
        if let Some(e) = b.poll() {
            events.push(e);
        }
    }
    events
}
#[test]
fn pin_command_queries_card_before_publishing_ready() {
    let (mut b, w, id) = backend();
    let t = ticket(id, 1);
    b.submit(Command {
        ticket: t,
        kind: CommandKind::UnlockPin(SecretDigits::pin("9876").unwrap()),
    })
    .unwrap();
    assert!(drain(&mut b).is_empty());
    assert_eq!(tx(&w), b"AT+CPIN=\"9876\"\r");
    feed(&w, b"\r\nOK\r\n");
    assert!(drain(&mut b).is_empty());
    assert_eq!(tx(&w), b"AT+CPIN?\r");
    feed(&w, b"\r\n+CPIN: READY\r\n\r\nOK\r\n");
    let mut events = drain(&mut b);
    assert!(events.contains(&Event::Sim {
        subscription: id,
        modem_epoch: 1,
        state: SimState::Ready,
        pin_remaining: None,
        puk_remaining: None
    }));
    assert_eq!(tx(&w), b"AT+CPINR\r");
    feed(
        &w,
        b"+CPINR: \"SIM PIN\",3,3\r\n+CPINR: \"SIM PUK\",10,10\r\nOK\r\n",
    );
    events.extend(drain(&mut b));
    assert!(events.contains(&Event::Sim {
        subscription: id,
        modem_epoch: 1,
        state: SimState::Ready,
        pin_remaining: Some(3),
        puk_remaining: Some(10)
    }));
    assert!(events.contains(&Event::Completed {
        ticket: t,
        result: Ok(())
    }));
}
#[test]
fn rejected_pin_requeries_real_state_and_retries_without_claiming_success() {
    let (mut b, w, id) = backend();
    let t = ticket(id, 1);
    b.submit(Command {
        ticket: t,
        kind: CommandKind::UnlockPin(SecretDigits::pin("1234").unwrap()),
    })
    .unwrap();
    drain(&mut b);
    tx(&w);
    feed(&w, b"+CME ERROR: 16\r\n");
    assert!(drain(&mut b).is_empty());
    assert_eq!(tx(&w), b"AT+CPIN?\r");
    feed(&w, b"+CPIN: SIM PUK\r\nOK\r\n");
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CPINR\r");
    feed(
        &w,
        b"+CPINR: \"SIM PIN\",0,3\r\n+CPINR: \"SIM PUK\",8,10\r\n+CPINR: \"SIM PIN2\",3\r\nOK\r\n",
    );
    let events = drain(&mut b);
    assert!(events.contains(&Event::Sim {
        subscription: id,
        modem_epoch: 1,
        state: SimState::PukRequired,
        pin_remaining: Some(0),
        puk_remaining: Some(8)
    }));
    assert!(events.contains(&Event::Completed {
        ticket: t,
        result: Err(Error::Rejected)
    }));
    assert!(!events.contains(&Event::Completed {
        ticket: t,
        result: Ok(())
    }));
}
#[test]
fn pin_ok_without_observed_ready_is_never_success() {
    let (mut b, w, id) = backend();
    let t = ticket(id, 1);
    b.submit(Command {
        ticket: t,
        kind: CommandKind::UnlockPin(SecretDigits::pin("1234").unwrap()),
    })
    .unwrap();
    drain(&mut b);
    tx(&w);
    feed(&w, b"OK\r\n");
    drain(&mut b);
    tx(&w);
    feed(&w, b"OK\r\n");
    drain(&mut b);
    tx(&w); // missing CPIN observation
    feed(&w, b"ERROR\r\n");
    assert!(drain(&mut b).contains(&Event::Completed {
        ticket: t,
        result: Err(Error::OutcomeUnknown)
    }));
}
#[test]
fn failed_sim_read_after_pin_acceptance_is_unknown_not_an_invented_bad_pin() {
    let (mut backend, wire, id) = backend();
    let ticket = ticket(id, 1);
    backend
        .submit(Command {
            ticket,
            kind: CommandKind::UnlockPin(SecretDigits::pin("1234").unwrap()),
        })
        .unwrap();
    drain(&mut backend);
    feed(&wire, b"OK\r\n");
    drain(&mut backend);
    feed(&wire, b"ERROR\r\n");
    assert!(drain(&mut backend).contains(&Event::Completed {
        ticket,
        result: Err(Error::OutcomeUnknown)
    }));
}
const REPORT: &str = "02040A912143658709621151214365006211512153650000";
#[test]
fn stored_report_is_private_until_commit_and_never_guesses_a_message_id() {
    let (mut b, w, _) = backend();
    feed(&w, b"+CDSI: \"SR\",7\r\n");
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CMGF=0\r");
    feed(&w, b"OK\r\n");
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CPMS=\"SR\"\r");
    feed(&w, b"OK\r\n");
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CMGR=7\r");
    feed(
        &w,
        format!("+CMGR: 0,,{}\r\n00{REPORT}\r\n", REPORT.len() / 2).as_bytes(),
    );
    drain(&mut b);
    assert!(b.poll_delivery_report().is_none());
    feed(&w, b"OK\r\n");
    assert!(drain(&mut b).is_empty());
    let report = b.poll_delivery_report().unwrap();
    assert_eq!(report.report.reference, 4);
    assert_eq!(report.report.category, sms::DeliveryStatus::Delivered);
    assert_eq!(report.raw_tpdu.as_bytes().len(), REPORT.len() / 2);
    assert!(b.poll_received().is_none());
    assert!(tx(&w).is_empty());
    b.acknowledge_received(report.token).unwrap();
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CPMS=\"SR\"\r");
    feed(&w, b"OK\r\n");
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CMGD=7\r");
}
#[test]
fn direct_report_ack_is_explicit_and_follows_durable_commit() {
    for ack in [false, true] {
        let (mut b, w, _) = backend();
        b.configure_direct_reports(ack).unwrap();
        feed(
            &w,
            format!("+CDS: {}\r\n00{REPORT}\r\n", REPORT.len() / 2).as_bytes(),
        );
        assert!(drain(&mut b).is_empty());
        let report = b.poll_delivery_report().unwrap();
        assert!(tx(&w).is_empty());
        b.acknowledge_received(report.token).unwrap();
        drain(&mut b);
        assert_eq!(
            tx(&w),
            if ack {
                b"AT+CNMA=1\r".as_slice()
            } else {
                b"".as_slice()
            }
        );
        if ack {
            feed(&w, b"OK\r\n");
            drain(&mut b);
        }
        assert_eq!(b.acknowledge_received(report.token), Err(Error::Stale));
    }
}
#[test]
fn malformed_or_revoked_direct_reports_are_not_acknowledged() {
    for input in [
        format!("+CDS: 1\r\n00{REPORT}\r\n"),
        "+CDS: 22\r\n000204ZZ\r\nOK\r\n".into(),
    ] {
        let (mut b, w, _) = backend();
        b.configure_direct_reports(true).unwrap();
        feed(&w, input.as_bytes());
        drain(&mut b);
        assert!(b.blocked());
        assert!(b.poll_delivery_report().is_none());
        assert!(tx(&w).is_empty());
    }
    let (mut b, w, _) = backend();
    b.configure_direct_reports(true).unwrap();
    feed(
        &w,
        format!("+CDS: {}\r\n00{REPORT}\r\n", REPORT.len() / 2).as_bytes(),
    );
    drain(&mut b);
    let report = b.poll_delivery_report().unwrap();
    b.revoke(1).unwrap();
    assert_eq!(
        b.acknowledge_received(report.token),
        Err(Error::Unavailable)
    );
    assert!(tx(&w).is_empty());
}
#[test]
fn explicit_recovery_uses_fresh_discovery_preserves_ids_and_requires_new_observations() {
    let (mut modem, wire, _) = backend();
    let mut owner = Telephony::new();
    let sub = owner
        .insert_subscription(
            SimKind::Physical { slot: 0 },
            Capabilities {
                voice: true,
                sms: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(owner.begin_recovery(&mut modem, 0, 100), Err(Error::Locked));
    owner.unlock();
    owner.set_allowed(true);
    owner.query(sub, 1, 100, &mut modem).unwrap();
    owner.revoke_backend(&mut modem).unwrap();
    wire.borrow_mut().recovery_supported = true;
    let ticket = owner.begin_recovery(&mut modem, 2, 100).unwrap();
    assert_eq!(ticket.modem_epoch(), 3);
    assert_eq!(
        owner.poll_recovery(&mut modem, ticket, 3),
        Ok(RecoveryStatus::Pending)
    );
    owner.set_allowed(true);
    assert!(!owner.snapshot().allowed);
    feed(&wire, b"+CPIN: READY\r\n");
    wire.borrow_mut().recovery_ready = true;
    assert_eq!(
        owner.poll_recovery(&mut modem, ticket, 4),
        Ok(RecoveryStatus::Ready)
    );
    assert!(!owner.modem_reinit_required());
    assert!(owner.snapshot().allowed);
    let current = owner.snapshot().subscriptions[0].unwrap();
    assert_eq!(current.id, sub);
    assert_eq!(current.sim, SimState::Unknown);
    assert!(!current.radio_enabled);
    assert!(modem.subscription_identity(sub).is_some());
    assert_eq!(
        owner.apply(
            Event::Sim {
                subscription: sub,
                modem_epoch: 1,
                state: SimState::Ready,
                pin_remaining: None,
                puk_remaining: None
            },
            5
        ),
        Err(Error::Stale)
    );
    assert_eq!(
        owner.poll_recovery(&mut modem, ticket, 5),
        Err(Error::Stale)
    );
    assert!(wire.borrow().rx.is_empty());
    owner.query(sub, 5, 100, &mut modem).unwrap();
    owner.poll(&mut modem, 5, 16).unwrap();
    assert_eq!(tx(&wire), b"AT+CPIN?\r");
}
#[test]
fn recovery_timeout_and_lock_never_reopen_the_revoked_modem() {
    for lock in [false, true] {
        let (mut modem, wire, _) = backend();
        let mut owner = Telephony::new();
        owner.unlock();
        owner.revoke_backend(&mut modem).unwrap();
        wire.borrow_mut().recovery_supported = true;
        let ticket = owner.begin_recovery(&mut modem, 1, 5).unwrap();
        if lock {
            owner.lock();
        }
        wire.borrow_mut().recovery_ready = true;
        assert_eq!(
            owner.poll_recovery(&mut modem, ticket, if lock { 2 } else { 6 }),
            Err(if lock { Error::Locked } else { Error::Timeout })
        );
        assert!(owner.modem_reinit_required());
        assert!(!owner.snapshot().allowed);
        assert!(modem.blocked());
        assert_eq!(
            owner.poll_recovery(&mut modem, ticket, 7),
            Err(Error::Stale)
        );
    }
}
#[test]
fn sms_runs_pdu_mode_prompt_and_reference_without_guessing_success() {
    let (mut b, w, id) = backend();
    let t = ticket(id, 1);
    let pdu = sms::encode_submit("+1234567890", "hello", Default::default()).unwrap();
    let n = pdu.as_bytes().len();
    b.submit(Command {
        ticket: t,
        kind: CommandKind::SendSms {
            message: MessageId::from_raw(2).unwrap(),
            tpdu: pdu,
        },
    })
    .unwrap();
    assert!(drain(&mut b).is_empty());
    assert_eq!(tx(&w), b"AT+CMGF=0\r");
    feed(&w, b"\r\nOK\r\n");
    assert!(drain(&mut b).is_empty());
    assert_eq!(tx(&w), format!("AT+CMGS={n}\r").as_bytes());
    feed(&w, b"\r\n> ");
    assert!(drain(&mut b).is_empty());
    let sent = tx(&w);
    assert_eq!(sent, b"0001000A912143658709000005E8329BFD06\x1a");
    feed(&w, b"\r\n+CMGS: 13\r\n\r\nOK\r\n");
    assert_eq!(
        drain(&mut b),
        vec![Event::SmsAccepted {
            ticket: t,
            reference: 13
        }]
    );
}
#[test]
fn sms_ok_without_message_reference_is_unknown() {
    let (mut b, w, id) = backend();
    let t = ticket(id, 1);
    b.submit(Command {
        ticket: t,
        kind: CommandKind::SendSms {
            message: MessageId::from_raw(2).unwrap(),
            tpdu: sms::encode_submit("123", "body", Default::default()).unwrap(),
        },
    })
    .unwrap();
    drain(&mut b);
    tx(&w);
    feed(&w, b"OK\r\n");
    drain(&mut b);
    tx(&w);
    feed(&w, b"> ");
    drain(&mut b);
    tx(&w);
    feed(&w, b"OK\r\n");
    assert_eq!(
        drain(&mut b),
        vec![Event::Completed {
            ticket: t,
            result: Err(Error::OutcomeUnknown)
        }]
    );
}
#[test]
fn actual_call_query_updates_call_and_prevents_command_interleaving() {
    let (mut b, w, id) = backend();
    let call = CallId::from_raw(2).unwrap();
    let t = ticket(id, 1);
    b.submit(Command {
        ticket: t,
        kind: CommandKind::Dial {
            call,
            number: DialNumber::new("123").unwrap(),
            emergency: false,
        },
    })
    .unwrap();
    drain(&mut b);
    assert_eq!(tx(&w), b"ATD123;\r");
    feed(&w, b"OK\r\n");
    assert_eq!(
        drain(&mut b),
        vec![Event::Completed {
            ticket: t,
            result: Ok(())
        }]
    );
    assert_eq!(tx(&w), b"AT+CLCC\r");
    assert_eq!(
        b.submit(Command {
            ticket: ticket(id, 3),
            kind: CommandKind::SetRadio(false)
        }),
        Err(Error::Busy)
    );
    feed(&w, b"+CLCC: 1,0,0,0,0,\"123\",129\r\nOK\r\n");
    let events = drain(&mut b);
    assert!(events.contains(&Event::CallChanged {
        subscription: id,
        modem_epoch: 1,
        call,
        state: CallState::Active,
        network_id: Some(1)
    }));
    b.submit(Command {
        ticket: ticket(id, 4),
        kind: CommandKind::Hangup(call),
    })
    .unwrap();
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CHLD=11\r");
    feed(&w, b"OK\r\n");
    let events = drain(&mut b);
    assert!(events.iter().any(|e| matches!(
        e,
        Event::CallChanged {
            state: CallState::Ended,
            ..
        }
    )));
}
#[test]
fn failed_internal_call_query_does_not_deadlock_or_end_existing_calls() {
    let (mut b, w, id) = backend();
    let call = CallId::from_raw(3).unwrap();
    b.bind_call(call, 1);
    feed(&w, b"RING\r\n");
    assert!(drain(&mut b).is_empty());
    assert_eq!(tx(&w), b"AT+CLCC\r");
    feed(&w, b"+CME ERROR: 30\r\n");
    assert!(drain(&mut b).is_empty());
    b.submit(Command {
        ticket: ticket(id, 4),
        kind: CommandKind::Answer(call),
    })
    .unwrap();
    drain(&mut b);
    assert_eq!(tx(&w), b"ATA\r");
}

const INCOMING_TPDU: &str = "000A91214365870900006211512143650005E8329BFD06";
fn read_stored(b: &mut AtBackend<Channel>, w: &Rc<RefCell<Wire>>, index: u16) {
    feed(w, format!("+CMTI: \"SM\",{index}\r\n").as_bytes());
    assert!(drain(b).is_empty());
    assert_eq!(tx(w), b"AT+CMGF=0\r");
    feed(w, b"OK\r\n");
    drain(b);
    assert_eq!(tx(w), b"AT+CPMS=\"SM\"\r");
    feed(w, b"+CPMS: 1,20,1,20,1,20\r\nOK\r\n");
    drain(b);
    assert_eq!(tx(w), format!("AT+CMGR={index}\r").as_bytes());
}
#[test]
fn received_sms_is_private_and_never_deleted_before_explicit_durable_ack() {
    let (mut b, w, id) = backend();
    read_stored(&mut b, &w, 7);
    feed(
        &w,
        format!(
            "+CMGR: 0,,{}\r\n00{INCOMING_TPDU}\r\n",
            INCOMING_TPDU.len() / 2
        )
        .as_bytes(),
    );
    assert!(drain(&mut b).is_empty());
    assert!(b.poll_received().is_none());
    assert!(tx(&w).is_empty());
    feed(&w, b"OK\r\n");
    drain(&mut b);
    let received = b.poll_received().expect("complete receipt");
    assert_eq!(received.message.origin.as_str(), "+1234567890");
    assert_eq!(received.message.text.as_str(), "hello");
    assert_eq!(received.token.subscription(), id);
    let mut raw = [0u8; 64];
    let n = sms::decode_hex(INCOMING_TPDU.as_bytes(), &mut raw).unwrap();
    assert_eq!(received.raw_tpdu.as_bytes(), &raw[..n]);
    assert!(!format!("{received:?}").contains("hello"));
    assert!(b.poll_received().is_none());
    drain(&mut b);
    assert!(tx(&w).is_empty());
    b.acknowledge_received(received.token).unwrap();
    assert_eq!(b.acknowledge_received(received.token), Err(Error::Busy));
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CPMS=\"SM\"\r");
    feed(&w, b"OK\r\n");
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CMGD=7\r");
    feed(&w, b"OK\r\n");
    drain(&mut b);
    assert_eq!(b.acknowledge_received(received.token), Err(Error::Stale));
}
#[test]
fn malformed_or_truncated_sms_stays_in_modem_and_does_not_emit_receipt() {
    for header in [
        "+CMGR: 0,\",22",
        "+CMGR: 0,,999",
        "+CMGR: 0,,1",
        "+CMGR: 0,,+21",
    ] {
        let (mut b, w, _) = backend();
        read_stored(&mut b, &w, 1);
        feed(
            &w,
            format!("{header}\r\n00{INCOMING_TPDU}\r\nOK\r\n").as_bytes(),
        );
        drain(&mut b);
        assert!(b.poll_received().is_none());
        assert!(tx(&w).is_empty());
        assert!(b.inbox_rescan_required());
        assert!(!b.blocked());
    }
}
#[test]
fn incoming_capacity_and_timeout_fail_closed_without_deleting_any_message() {
    let (mut b, w, _) = backend();
    feed(&w,b"+CMTI: \"SM\",1\r\n+CMTI: \"SM\",2\r\n+CMTI: \"SM\",3\r\n+CMTI: \"SM\",4\r\n+CMTI: \"SM\",5\r\n");
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CMGF=0\r");
    assert!(b.inbox_rescan_required());
    assert_eq!(b.next_deadline(), Some(30_000_000));
    b.set_time(30_000_000);
    assert!(b.blocked());
    assert!(w.borrow().quiesced);
    assert!(b.poll_received().is_none());
    assert!(!String::from_utf8_lossy(&tx(&w)).contains("CMGD"));
}
#[test]
fn revoke_invalidates_receipts_and_queued_deletion() {
    let (mut b, w, _) = backend();
    read_stored(&mut b, &w, 2);
    feed(
        &w,
        format!(
            "+CMGR: 1,,{}\r\n00{INCOMING_TPDU}\r\nOK\r\n",
            INCOMING_TPDU.len() / 2
        )
        .as_bytes(),
    );
    drain(&mut b);
    let receipt = b.poll_received().unwrap();
    b.acknowledge_received(receipt.token).unwrap();
    b.revoke(1).unwrap();
    assert_eq!(
        b.acknowledge_received(receipt.token),
        Err(Error::Unavailable)
    );
    drain(&mut b);
    assert!(tx(&w).is_empty());
}
#[test]
fn discovery_binds_real_observed_slot_without_io_or_manufactured_ready_state() {
    let (_, w, _) = backend();
    let descriptor = SubscriptionDescriptor {
        kind: SimKind::Physical { slot: 1 },
        capabilities: Capabilities {
            sms: true,
            ..Default::default()
        },
    };
    let mut b = AtBackend::unbound(Channel(w.clone()), descriptor, 1).unwrap();
    feed(&w, b"+CPIN: READY\r\n");
    assert!(drain(&mut b).is_empty());
    assert!(tx(&w).is_empty());
    let mut owner = Telephony::new();
    assert_eq!(owner.discover_backend(&mut b), Ok(1));
    let s = owner.snapshot().subscriptions[0].unwrap();
    assert_eq!(s.kind, descriptor.kind);
    assert_eq!(s.sim, SimState::Unknown);
    assert!(tx(&w).is_empty());
    assert_eq!(owner.discover_backend(&mut b), Ok(0));
    owner.poll(&mut b, 1, 16).unwrap();
    assert_eq!(
        owner.snapshot().subscriptions[0].unwrap().sim,
        SimState::Ready
    );
    assert!(core::mem::size_of::<AtBackend<Channel>>() < 8 * 1024);
}
#[test]
fn revoked_at_transport_cannot_be_readmitted_by_policy_discovery_or_late_urcs() {
    let (_, wire, _) = backend();
    let descriptor = SubscriptionDescriptor {
        kind: SimKind::Physical { slot: 0 },
        capabilities: Capabilities {
            voice: true,
            sms: true,
            ..Default::default()
        },
    };
    let mut modem = AtBackend::unbound(Channel(wire.clone()), descriptor, 1).unwrap();
    modem
        .set_subscription_identity(SubscriptionIdentity {
            stable_sim: [3; 32],
            modem_identity: [4; 32],
        })
        .unwrap();
    let mut owner = Telephony::new();
    owner.discover_backend(&mut modem).unwrap();
    let id = owner.snapshot().subscriptions[0].unwrap().id;
    owner.unlock();
    owner.set_allowed(true);
    feed(&wire, b"+CPIN: READY\r\n");
    owner.poll(&mut modem, 1, 16).unwrap();
    assert_eq!(
        owner.snapshot().subscriptions[0].unwrap().sim,
        SimState::Ready
    );
    assert!(modem.subscription_identity(id).is_some());

    owner.revoke_voice(&mut modem).unwrap();
    assert!(wire.borrow().quiesced);
    assert!(modem.blocked());
    assert!(modem.subscription_identity(id).is_none());
    assert!(owner.modem_reinit_required());
    let revoked = owner.snapshot();
    assert_eq!(revoked.modem_epoch, 2);
    assert_eq!(revoked.subscriptions[0].unwrap().sim, SimState::Unknown);
    owner.set_allowed(true);
    assert_eq!(owner.snapshot(), revoked);
    assert_eq!(owner.discover_backend(&mut modem), Err(Error::Unavailable));
    assert_eq!(modem.discover_subscriptions(), Err(Error::Unavailable));
    assert_eq!(
        modem.bind_subscription(descriptor.kind, id, 2),
        Err(Error::Unavailable)
    );

    // Neither queued bytes nor a stale supervisor receipt-enable can restart
    // transport work, publish Ready, or begin reading private SMS storage.
    modem.set_private_reception(true);
    feed(&wire, b"+CPIN: READY\r\n+CMTI: \"SM\",3\r\nRING\r\n");
    let queued = wire.borrow().rx.len();
    assert_eq!(owner.poll(&mut modem, 2, 16), Err(Error::Unavailable));
    assert!(drain(&mut modem).is_empty());
    assert!(modem.poll_received().is_none());
    assert_eq!(wire.borrow().rx.len(), queued);
    assert!(tx(&wire).is_empty());
    assert_eq!(owner.snapshot(), revoked);
}
#[test]
fn locked_private_receipt_stays_on_modem_and_restarts_only_after_unlock() {
    let (mut b, w, _) = backend();
    b.set_private_reception(false);
    feed(&w, b"+CMTI: \"SM\",3\r\n");
    drain(&mut b);
    assert!(tx(&w).is_empty());
    b.set_private_reception(true);
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CMGF=0\r");
    feed(&w, b"OK\r\n");
    drain(&mut b);
    tx(&w);
    feed(&w, b"OK\r\n");
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CMGR=3\r");
    b.set_private_reception(false);
    feed(
        &w,
        format!(
            "+CMGR: 0,,{}\r\n00{INCOMING_TPDU}\r\nOK\r\n",
            INCOMING_TPDU.len() / 2
        )
        .as_bytes(),
    );
    drain(&mut b);
    assert!(b.poll_received().is_none());
    assert!(tx(&w).is_empty());
    assert!(!b.blocked());
    b.set_private_reception(true);
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CMGF=0\r");
}
#[test]
fn identity_is_trusted_optional_not_public_and_invalidated_by_modem_revocation() {
    let (mut b, _, id) = backend();
    assert!(b.subscription_identity(id).is_none());
    assert_eq!(
        b.set_subscription_identity(SubscriptionIdentity {
            stable_sim: [0; 32],
            modem_identity: [2; 32]
        }),
        Err(Error::Invalid)
    );
    b.set_subscription_identity(SubscriptionIdentity {
        stable_sim: [1; 32],
        modem_identity: [2; 32],
    })
    .unwrap();
    let identity = b.subscription_identity(id).unwrap();
    assert_eq!(identity.stable_sim, [1; 32]);
    assert_eq!(format!("{identity:?}"), "SubscriptionIdentity([redacted])");
    assert_eq!(
        b.set_subscription_identity(SubscriptionIdentity {
            stable_sim: [3; 32],
            modem_identity: [2; 32]
        }),
        Err(Error::Stale)
    );
    b.revoke(1).unwrap();
    assert!(b.subscription_identity(id).is_none());
}
#[test]
fn short_writes_do_not_repeat_bytes_and_revoke_stops_queued_work() {
    let (mut b, w, id) = backend();
    w.borrow_mut().chunk = 1;
    b.submit(Command {
        ticket: ticket(id, 1),
        kind: CommandKind::SetRadio(true),
    })
    .unwrap();
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CFUN=1\r");
    b.revoke(1).unwrap();
    assert!(w.borrow().quiesced);
    assert!(b.blocked());
    feed(&w, b"OK\r\n");
    assert!(drain(&mut b).is_empty());
    assert!(tx(&w).is_empty());
    assert_eq!(
        b.submit(Command {
            ticket: ticket(id, 2),
            kind: CommandKind::SetRadio(true)
        }),
        Err(Error::Unavailable)
    );
}
#[test]
fn transport_error_has_unknown_outcome_and_cannot_be_reused() {
    let (mut b, w, id) = backend();
    let t = ticket(id, 1);
    b.submit(Command {
        ticket: t,
        kind: CommandKind::SetRadio(true),
    })
    .unwrap();
    w.borrow_mut().fail = true;
    assert_eq!(
        drain(&mut b),
        vec![Event::Completed {
            ticket: t,
            result: Err(Error::OutcomeUnknown)
        }]
    );
    assert!(b.blocked());
    assert!(w.borrow().quiesced);
}
#[test]
fn unsolicited_ring_is_bound_to_the_owner_identity() {
    let (mut b, w, id) = backend();
    let mut owner = Telephony::new();
    let owned = owner
        .insert_subscription(
            SimKind::Physical { slot: 0 },
            Capabilities {
                voice: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(owned, id);
    owner.unlock();
    owner.set_allowed(true);
    owner
        .apply(
            Event::Sim {
                subscription: id,
                modem_epoch: 1,
                state: SimState::Ready,
                pin_remaining: None,
                puk_remaining: None,
            },
            0,
        )
        .unwrap();
    owner
        .apply(
            Event::Radio {
                subscription: id,
                modem_epoch: 1,
                enabled: true,
            },
            0,
        )
        .unwrap();
    owner
        .apply(
            Event::Registration {
                subscription: id,
                modem_epoch: 1,
                state: Registration::Home,
            },
            0,
        )
        .unwrap();
    feed(&w, b"RING\r\n");
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CLCC\r");
    feed(&w, b"+CLCC: 2,1,4,0,0\r\nOK\r\n");
    owner.poll(&mut b, 0, 16).unwrap();
    let call = owner.snapshot().calls[0].unwrap();
    owner
        .call_action(call.id, CallAction::Answer, 0, 100, &mut b)
        .unwrap();
    drain(&mut b);
    assert_eq!(tx(&w), b"ATA\r");
}

const WAP_TPDU: &str = "400A9121436587090004621151214365000B0605040B8423F070757368";
fn wap_response(w: &Rc<RefCell<Wire>>) {
    feed(
        w,
        format!("+CMGR: 0,,{}\r\n00{WAP_TPDU}\r\nOK\r\n", WAP_TPDU.len() / 2).as_bytes(),
    );
}
#[test]
fn binary_wap_requires_its_private_gate_and_keeps_modem_storage_until_ack() {
    let (mut b, w, _) = backend();
    read_stored(&mut b, &w, 8);
    wap_response(&w);
    drain(&mut b);
    assert!(b.poll_received().is_none());
    assert!(b.poll_wap_push().is_none());
    assert!(tx(&w).is_empty());
    b.set_wap_reception(true);
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CMGF=0\r");
    feed(&w, b"OK\r\n");
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CPMS=\"SM\"\r");
    feed(&w, b"OK\r\n");
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CMGR=8\r");
    wap_response(&w);
    drain(&mut b);
    let first = b.poll_wap_push().unwrap();
    assert_eq!(first.message.data(), b"push");
    assert!(b.poll_received().is_none());
    assert!(tx(&w).is_empty());
    b.set_wap_reception(false);
    assert_eq!(b.acknowledge_received(first.token), Err(Error::Stale));
    drain(&mut b);
    assert!(tx(&w).is_empty());
    b.set_wap_reception(true);
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CMGF=0\r");
    feed(&w, b"OK\r\n");
    drain(&mut b);
    tx(&w);
    feed(&w, b"OK\r\n");
    drain(&mut b);
    tx(&w);
    wap_response(&w);
    drain(&mut b);
    let second = b.poll_wap_push().unwrap();
    assert_ne!(first.token, second.token);
    b.acknowledge_received(second.token).unwrap();
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CPMS=\"SM\"\r");
    feed(&w, b"OK\r\n");
    drain(&mut b);
    assert_eq!(tx(&w), b"AT+CMGD=8\r");
}
