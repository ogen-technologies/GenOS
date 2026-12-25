//! Compile the production supervisor bridge on the host; replay actual AT
//! receipt transport and inject storage failures, without hardware or a vault.
#[path = "../../../kernel/src/service/connectivity/journal.rs"]
mod bridge;

use bridge::{Journal, Store};
use gen_app_contract::{AppError, AppId, Text, telephony_request::Request};
use gen_runtime::communication_store::{IncomingSms, JournalId, OutgoingContext, State};
use gen_telephony::{
    Backend, Error, MessageId, MessageState, Snapshot, SubscriptionId, SubscriptionIdentity,
    modem::{AtBackend, Transport},
};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};

fn id(value: u64) -> JournalId {
    let mut bytes = [1; 40];
    bytes[32..].copy_from_slice(&value.to_le_bytes());
    JournalId::from_bytes(&bytes).unwrap()
}
fn request() -> Request {
    Request::Sms {
        number: Text::literal("+33123456789"),
        text: Text::literal("test message"),
    }
}
fn context() -> OutgoingContext {
    OutgoingContext {
        subscription: 1,
        stable_sim: [3; 32],
        modem_identity: [4; 32],
        at: 23,
    }
}
#[derive(Default)]
struct Disk {
    trace: Vec<&'static str>,
    states: Vec<(JournalId, State)>,
    fail_intent: bool,
    fail_status: bool,
    fail_receive: bool,
    fail_call: bool,
    next: u64,
    current: Option<Rc<Cell<bool>>>,
}
impl Store for Disk {
    fn received_sealed(&mut self, sms: IncomingSms<'_>) -> Result<(), AppError> {
        self.received(sms).map(|_| {
            self.trace.push("sealed");
        })
    }
    fn intent_identified(
        &mut self,
        owner: AppId,
        _: gen_app_contract::telephony_request::IntentId,
        request: &Request,
        context: OutgoingContext,
    ) -> Result<gen_runtime::communication_store::SaveIntent, AppError> {
        if self.next != 0 {
            self.trace.push("existing-intent");
            return Ok(gen_runtime::communication_store::SaveIntent {
                id: id(self.next),
                created: false,
                state: State::Unknown,
            });
        }
        let id = self.intent(owner, request, context)?;
        Ok(gen_runtime::communication_store::SaveIntent {
            id,
            created: true,
            state: State::Intent,
        })
    }
    fn intent(
        &mut self,
        owner: AppId,
        _: &Request,
        context: OutgoingContext,
    ) -> Result<JournalId, AppError> {
        self.trace.push("intent");
        assert_eq!(owner, AppId::Messages);
        assert_eq!(context.subscription, 1);
        assert_eq!(context.stable_sim, [3; 32]);
        assert_eq!(context.modem_identity, [4; 32]);
        assert_eq!(context.at, 23);
        if self.fail_intent {
            return Err(AppError::Storage);
        }
        self.next += 1;
        Ok(id(self.next))
    }
    fn status(&mut self, id: JournalId, state: State) -> Result<(), AppError> {
        self.trace.push("status");
        if self.fail_status {
            return Err(AppError::Storage);
        }
        let previous = self
            .states
            .iter()
            .rev()
            .find(|(found, _)| *found == id)
            .map(|(_, state)| *state)
            .unwrap_or(State::Intent);
        assert!(
            previous.may_advance_to(state),
            "nonmonotone live journal transition {previous:?} -> {state:?}"
        );
        self.states.push((id, state));
        if let Some(current) = &self.current {
            current.set(false);
        }
        Ok(())
    }
    fn received(&mut self, sms: IncomingSms<'_>) -> Result<JournalId, AppError> {
        self.trace.push("received");
        assert_eq!(sms.subscription, 1);
        assert_eq!(sms.stable_sim, [3; 32]);
        assert_eq!(sms.modem_identity, [4; 32]);
        assert_eq!(sms.origin, "+1234567890");
        assert_eq!(sms.text, "hello");
        assert_eq!(sms.tpdu.len(), 23);
        if self.fail_receive {
            return Err(AppError::Storage);
        }
        if let Some(current) = &self.current {
            current.set(false);
        }
        Ok(id(127))
    }
    fn incoming_call(
        &mut self,
        context: OutgoingContext,
        state: State,
    ) -> Result<JournalId, AppError> {
        self.trace.push("incoming-call");
        assert_eq!(context.subscription, 1);
        assert_eq!(context.stable_sim, [3; 32]);
        assert_eq!(context.modem_identity, [4; 32]);
        if self.fail_call {
            return Err(AppError::Storage);
        }
        self.next += 1;
        let id = id(self.next);
        self.states.push((id, state));
        Ok(id)
    }
}
fn journal() -> Journal {
    let mut journal = Journal::new();
    journal.unlock();
    journal
}

#[test]
fn durable_intent_and_inflight_precede_submission_and_bind_to_real_ids() {
    let mut journal = journal();
    let mut disk = Disk::default();
    let reservation = journal
        .prepare(&mut disk, AppId::Messages, &request(), context(), 4, || {
            true
        })
        .unwrap();
    assert_eq!(disk.trace, ["intent", "status"]);
    assert_eq!(disk.states, [(id(1), State::InFlight)]);
    let message = MessageId::from_raw(91).unwrap();
    journal.bind_message(reservation, message);
    let mut snapshot = Snapshot::EMPTY;
    snapshot.modem_epoch = 4;
    snapshot.messages[0] = Some(gen_telephony::Message {
        id: message,
        subscription: SubscriptionId::from_raw(1).unwrap(),
        state: MessageState::Submitted,
        network_reference: Some(7),
        parts_total: 2,
        parts_submitted: 2,
    });
    journal.observe(&snapshot);
    journal.flush(&mut disk, 10, || true);
    assert_eq!(disk.states.last(), Some(&(id(1), State::Submitted)));
    assert!(journal.take_completed_message().is_none());
    assert!(journal.take_notification().is_none());
    snapshot.messages[0].as_mut().unwrap().state = MessageState::Delivered;
    journal.observe(&snapshot);
    journal.flush(&mut disk, 20, || true);
    assert_eq!(disk.states.last(), Some(&(id(1), State::Delivered)));
    assert_eq!(journal.take_completed_message(), Some(message));
    assert!(journal.take_completed_message().is_none());
    assert!(journal.next_deadline().is_none());
}
#[test]
fn failed_commit_or_revocation_cannot_return_an_emission_reservation() {
    for fail_intent in [false, true] {
        let mut journal = journal();
        let mut disk = Disk {
            fail_intent,
            fail_status: !fail_intent,
            ..Default::default()
        };
        assert!(
            journal
                .prepare(&mut disk, AppId::Messages, &request(), context(), 1, || {
                    true
                })
                .is_err()
        );
        assert!(disk.states.is_empty());
        disk.fail_status = false;
        journal.flush(&mut disk, 0, || true);
        if !fail_intent {
            assert_eq!(disk.states, [(id(1), State::Failed)]);
        }
    }
    let current = Rc::new(Cell::new(true));
    let mut disk = Disk {
        current: Some(current.clone()),
        ..Default::default()
    };
    let mut journal = journal();
    assert!(
        journal
            .prepare(&mut disk, AppId::Messages, &request(), context(), 1, || {
                current.get()
            })
            .is_err()
    );
    assert_eq!(disk.states, [(id(1), State::InFlight)]);
    current.set(true);
    disk.current = None;
    journal.flush(&mut disk, 1, || true);
    assert_eq!(disk.states.last(), Some(&(id(1), State::Failed)));
}
#[test]
fn reset_is_uncertain_without_replay_or_rebinding_to_reused_modem_ids() {
    let mut journal = journal();
    let mut disk = Disk::default();
    let reservation = journal
        .prepare(&mut disk, AppId::Messages, &request(), context(), 1, || {
            true
        })
        .unwrap();
    let message = MessageId::from_raw(2).unwrap();
    journal.bind_message(reservation, message);
    let mut snapshot = Snapshot::EMPTY;
    snapshot.modem_epoch = 2;
    snapshot.messages[0] = Some(gen_telephony::Message {
        id: message,
        subscription: SubscriptionId::from_raw(1).unwrap(),
        state: MessageState::Delivered,
        network_reference: None,
        parts_total: 1,
        parts_submitted: 1,
    });
    journal.observe(&snapshot);
    journal.flush(&mut disk, 0, || true);
    assert_eq!(disk.states.last(), Some(&(id(1), State::Unknown)));
    assert_eq!(journal.take_notification(), Some(id(1)));
    journal.observe(&snapshot);
    journal.flush(&mut disk, 1, || true);
    assert!(journal.take_notification().is_none());
    journal.lock(true);
    journal.unlock();
    journal.observe(&snapshot);
    assert!(!journal.flush(&mut disk, 2, || true));
}
#[test]
fn failure_retries_are_bounded_and_lock_clears_notifications() {
    let mut journal = journal();
    let mut disk = Disk::default();
    let r = journal
        .prepare(&mut disk, AppId::Messages, &request(), context(), 1, || {
            true
        })
        .unwrap();
    journal.rejected(r);
    disk.fail_status = true;
    let mut now = 0;
    for _ in 0..6 {
        assert!(journal.flush(&mut disk, now, || true));
        if let Some(next) = journal.next_deadline() {
            assert!(next > now);
            assert!(!journal.flush(&mut disk, next - 1, || true));
            now = next;
        }
    }
    assert!(journal.next_deadline().is_none());
    journal.lock(false);
    journal.unlock();
    disk.fail_status = false;
    assert!(journal.flush(&mut disk, now, || true));
    journal.lock(false);
    assert!(journal.take_notification().is_none());
    assert!(journal.next_deadline().is_none());
}
#[test]
fn association_capacity_and_one_write_per_turn_are_bounded() {
    let mut journal = journal();
    let mut disk = Disk::default();
    for _ in 0..20 {
        let r = journal
            .prepare(&mut disk, AppId::Messages, &request(), context(), 1, || {
                true
            })
            .unwrap();
        journal.rejected(r);
    }
    assert!(!journal.capacity_available());
    assert!(
        journal
            .prepare(&mut disk, AppId::Messages, &request(), context(), 1, || {
                true
            })
            .is_err()
    );
    let before = disk.states.len();
    journal.flush(&mut disk, 0, || true);
    assert_eq!(disk.states.len(), before + 1);
    assert!(journal.capacity_available());
}

#[derive(Default)]
struct Wire {
    rx: VecDeque<u8>,
    tx: Vec<u8>,
}
#[derive(Clone)]
struct Channel(Rc<RefCell<Wire>>);
impl Transport for Channel {
    fn try_write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        let n = bytes.len().min(64);
        self.0.borrow_mut().tx.extend_from_slice(&bytes[..n]);
        Ok(n)
    }
    fn try_read(&mut self, bytes: &mut [u8]) -> Result<usize, Error> {
        let mut wire = self.0.borrow_mut();
        let n = bytes.len().min(wire.rx.len()).min(64);
        for byte in &mut bytes[..n] {
            *byte = wire.rx.pop_front().unwrap();
        }
        Ok(n)
    }
    fn quiesce(&mut self) -> Result<(), Error> {
        Ok(())
    }
}
struct Modem {
    at: AtBackend<Channel>,
    identity: bool,
    acks: usize,
}
impl Backend for Modem {
    fn submit(&mut self, command: gen_telephony::Command) -> Result<(), Error> {
        self.at.submit(command)
    }
    fn poll(&mut self) -> Option<gen_telephony::Event> {
        self.at.poll()
    }
    fn revoke(&mut self, epoch: u64) -> Result<(), Error> {
        self.at.revoke(epoch)
    }
    fn poll_received(&mut self) -> Option<gen_telephony::inbox::ReceivedSms> {
        self.at.poll_received()
    }
    fn poll_delivery_report(&mut self) -> Option<gen_telephony::inbox::ReceivedReport> {
        self.at.poll_delivery_report()
    }
    fn subscription_identity(&self, _: SubscriptionId) -> Option<SubscriptionIdentity> {
        self.identity.then_some(SubscriptionIdentity {
            stable_sim: [3; 32],
            modem_identity: [4; 32],
        })
    }
    fn acknowledge_received(
        &mut self,
        token: gen_telephony::inbox::ReceiptToken,
    ) -> Result<(), Error> {
        self.at.acknowledge_received(token)?;
        self.acks += 1;
        Ok(())
    }
}
fn received_modem() -> (Modem, Rc<RefCell<Wire>>) {
    let wire = Rc::new(RefCell::new(Wire::default()));
    let mut at = AtBackend::new(
        Channel(wire.clone()),
        SubscriptionId::from_raw(1).unwrap(),
        1,
    )
    .unwrap();
    for bytes in [
        &b"+CMTI: \"SM\",7\r\n"[..],
        b"OK\r\n",
        b"+CPMS: 1,20,1,20,1,20\r\nOK\r\n",
        b"+CMGR: 0,,23\r\n00000A91214365870900006211512143650005E8329BFD06\r\nOK\r\n",
    ] {
        wire.borrow_mut().rx.extend(bytes);
        for _ in 0..32 {
            at.poll();
        }
    }
    assert!(wire.borrow().tx.windows(10).any(|v| v == b"AT+CMGR=7\r"));
    (
        Modem {
            at,
            identity: true,
            acks: 0,
        },
        wire,
    )
}
#[test]
fn real_transport_receipt_is_committed_before_any_delete_ack() {
    let (mut modem, wire) = received_modem();
    let mut journal = journal();
    let mut disk = Disk {
        fail_receive: true,
        ..Default::default()
    };
    journal.receive(&mut disk, &mut modem, 1, 1_000_000, || true);
    assert_eq!(disk.trace, ["received"]);
    assert_eq!(modem.acks, 0);
    assert!(!wire.borrow().tx.windows(7).any(|v| v == b"AT+CMGD"));
    disk.fail_receive = false;
    journal.receive(&mut disk, &mut modem, 1, 1_000_001, || true);
    assert_eq!(disk.trace.len(), 1);
    let retry = journal.next_deadline().unwrap();
    journal.receive(&mut disk, &mut modem, 1, retry, || true);
    assert_eq!(disk.trace, ["received", "received"]);
    assert_eq!(modem.acks, 1);
    assert_eq!(journal.take_notification(), Some(id(127)));
    journal.receive(&mut disk, &mut modem, 1, retry + 1, || true);
    assert_eq!(disk.trace.len(), 2);
    assert!(journal.next_deadline().is_none());
}
#[test]
fn missing_stable_identity_or_stale_epoch_never_commits_or_acknowledges() {
    for stale in [false, true] {
        let (mut modem, _) = received_modem();
        modem.identity = stale;
        let mut journal = journal();
        let mut disk = Disk::default();
        journal.receive(&mut disk, &mut modem, if stale { 2 } else { 1 }, 0, || true);
        assert!(disk.trace.is_empty());
        assert_eq!(modem.acks, 0);
    }
}
#[test]
fn lock_and_revocation_after_commit_never_ack_or_publish_private_receipt() {
    let (mut modem, _) = received_modem();
    let mut journal = journal();
    let current = Rc::new(Cell::new(true));
    let mut disk = Disk {
        current: Some(current.clone()),
        ..Default::default()
    };
    journal.receive(&mut disk, &mut modem, 1, 0, || current.get());
    assert_eq!(disk.trace, ["received"]);
    assert_eq!(modem.acks, 0);
    assert!(journal.take_notification().is_none());
    assert!(journal.next_deadline().is_none());
    journal.unlock();
    current.set(true);
    disk.current = None;
    journal.receive(&mut disk, &mut modem, 1, 1, || true);
    assert_eq!(disk.trace.len(), 1);
    assert_eq!(modem.acks, 0);
}

#[test]
fn call_binding_uses_observed_state_and_shutdown_wipes_tracking() {
    let mut journal = journal();
    let mut disk = Disk::default();
    let r = journal
        .prepare(&mut disk, AppId::Messages, &request(), context(), 1, || {
            true
        })
        .unwrap();
    let call = gen_telephony::CallId::from_raw(7).unwrap();
    journal.bind_call(r, call);
    let mut snapshot = Snapshot::EMPTY;
    snapshot.calls[0] = Some(gen_telephony::Call {
        id: call,
        subscription: SubscriptionId::from_raw(1).unwrap(),
        state: gen_telephony::CallState::Active,
        network_id: Some(1),
        emergency: false,
    });
    journal.observe(&snapshot);
    journal.flush(&mut disk, 0, || true);
    assert_eq!(disk.states.last(), Some(&(id(1), State::Active)));
    journal.lock(true);
    journal.unlock();
    snapshot.calls[0].as_mut().unwrap().state = gen_telephony::CallState::Ended;
    journal.observe(&snapshot);
    assert!(!journal.flush(&mut disk, 1, || true));
    assert_eq!(disk.states.last(), Some(&(id(1), State::Active)));
}

#[test]
fn delayed_snapshots_cannot_regress_submitted_messages_or_active_calls() {
    let mut journal = journal();
    let mut disk = Disk::default();
    let r = journal
        .prepare(&mut disk, AppId::Messages, &request(), context(), 1, || {
            true
        })
        .unwrap();
    let message = MessageId::from_raw(7).unwrap();
    journal.bind_message(r, message);
    let mut snapshot = Snapshot::EMPTY;
    snapshot.messages[0] = Some(gen_telephony::Message {
        id: message,
        subscription: SubscriptionId::from_raw(1).unwrap(),
        state: MessageState::Submitted,
        network_reference: None,
        parts_total: 1,
        parts_submitted: 1,
    });
    journal.observe(&snapshot);
    journal.flush(&mut disk, 0, || true);
    snapshot.messages[0].as_mut().unwrap().state = MessageState::Submitting;
    journal.observe(&snapshot);
    assert!(!journal.flush(&mut disk, 1, || true));
    assert!(journal.next_deadline().is_none());
    let r = journal
        .prepare(&mut disk, AppId::Messages, &request(), context(), 1, || {
            true
        })
        .unwrap();
    let call = gen_telephony::CallId::from_raw(8).unwrap();
    journal.bind_call(r, call);
    snapshot.calls[0] = Some(gen_telephony::Call {
        id: call,
        subscription: SubscriptionId::from_raw(1).unwrap(),
        state: gen_telephony::CallState::Active,
        network_id: None,
        emergency: false,
    });
    journal.observe(&snapshot);
    journal.flush(&mut disk, 2, || true);
    snapshot.calls[0].as_mut().unwrap().state = gen_telephony::CallState::Alerting;
    journal.observe(&snapshot);
    assert!(!journal.flush(&mut disk, 3, || true));
    assert_eq!(disk.states.last(), Some(&(id(2), State::Active)));
}

fn incoming(
    state: gen_telephony::CallState,
    answered: bool,
) -> (
    Snapshot,
    [Option<gen_telephony::IncomingCallFacts>; gen_telephony::MAX_CALLS],
) {
    let mut snapshot = Snapshot::EMPTY;
    let call = gen_telephony::CallId::from_raw(8).unwrap();
    snapshot.calls[0] = Some(gen_telephony::Call {
        id: call,
        subscription: SubscriptionId::from_raw(1).unwrap(),
        state,
        network_id: None,
        emergency: false,
    });
    let mut facts = [None; gen_telephony::MAX_CALLS];
    facts[0] = Some(gen_telephony::IncomingCallFacts {
        call,
        answered,
        modem_epoch: 1,
    });
    (snapshot, facts)
}
#[test]
fn ended_incoming_call_keeps_answered_fact_and_does_not_duplicate_history() {
    for answered in [false, true] {
        let mut journal = journal();
        let mut disk = Disk::default();
        let (modem, _) = received_modem();
        let (snapshot, facts) = incoming(gen_telephony::CallState::Ended, answered);
        journal.observe_incoming(&snapshot, &facts, 10_000_000);
        assert!(journal.flush_incoming(&mut disk, &modem, 11_000_000, || true));
        assert_eq!(
            disk.states,
            [(
                id(1),
                if answered {
                    State::Ended
                } else {
                    State::Missed
                }
            )]
        );
        assert_eq!(journal.take_notification(), (!answered).then_some(id(1)));
        assert_eq!(
            journal.committed_incoming()[0],
            Some(snapshot.calls[0].unwrap().id)
        );
        journal.observe_incoming(&snapshot, &facts, 12_000_000);
        assert!(!journal.flush_incoming(&mut disk, &modem, 12_000_000, || true));
        assert_eq!(disk.trace, ["incoming-call"]);
    }
}
#[test]
fn locked_incoming_call_retains_only_public_facts_until_durable_unlock() {
    let mut journal = journal();
    let mut disk = Disk::default();
    let (modem, _) = received_modem();
    let (mut snapshot, mut facts) = incoming(gen_telephony::CallState::Incoming, false);
    journal.observe_incoming(&snapshot, &facts, 0);
    journal.lock(false);
    assert!(!journal.flush_incoming(&mut disk, &modem, 1, || true));
    snapshot.calls[0].as_mut().unwrap().state = gen_telephony::CallState::Active;
    facts[0].as_mut().unwrap().answered = true;
    journal.observe_incoming(&snapshot, &facts, 2);
    snapshot.calls[0].as_mut().unwrap().state = gen_telephony::CallState::Ended;
    journal.observe_incoming(&snapshot, &facts, 3);
    journal.unlock();
    assert!(journal.flush_incoming(&mut disk, &modem, 4, || true));
    assert_eq!(disk.states, [(id(1), State::Ended)]);
    assert!(journal.take_notification().is_none());
}
#[test]
fn failed_incoming_append_is_not_blindly_retried_after_ambiguous_disk_error() {
    let mut journal = journal();
    let mut disk = Disk {
        fail_call: true,
        ..Default::default()
    };
    let (modem, _) = received_modem();
    let (snapshot, facts) = incoming(gen_telephony::CallState::Incoming, false);
    journal.observe_incoming(&snapshot, &facts, 0);
    assert!(journal.flush_incoming(&mut disk, &modem, 1, || true));
    journal.lock(false);
    journal.unlock();
    disk.fail_call = false;
    assert!(!journal.flush_incoming(&mut disk, &modem, 100_000_000, || true));
    assert_eq!(disk.trace, ["incoming-call"]);
    assert!(journal.take_notification().is_none());
    assert!(journal.next_deadline().is_none());
}

#[test]
fn reset_incoming_facts_remain_uncertain_without_repeated_history_entries() {
    let mut journal = journal();
    let mut disk = Disk::default();
    let (modem, _) = received_modem();
    let (mut snapshot, facts) = incoming(gen_telephony::CallState::Incoming, false);
    journal.observe_incoming(&snapshot, &facts, 0);
    journal.flush_incoming(&mut disk, &modem, 1, || true);
    snapshot.modem_epoch = 2;
    snapshot.calls[0].as_mut().unwrap().state = gen_telephony::CallState::Unknown;
    for now in 2..5 {
        journal.observe_incoming(&snapshot, &facts, now);
        journal.flush_incoming(&mut disk, &modem, now, || true);
    }
    assert_eq!(disk.trace, ["incoming-call", "status"]);
    assert_eq!(disk.states.last(), Some(&(id(1), State::Unknown)));
    assert!(journal.take_notification().is_none());
    assert_eq!(
        journal.committed_incoming(),
        [None; gen_telephony::MAX_CALLS]
    );
}
#[test]
fn old_uncommitted_incoming_call_cannot_borrow_new_modem_sim_identity() {
    let mut journal = journal();
    let mut disk = Disk::default();
    let (modem, _) = received_modem();
    let (mut snapshot, facts) = incoming(gen_telephony::CallState::Unknown, false);
    snapshot.modem_epoch = 2;
    journal.observe_incoming(&snapshot, &facts, 0);
    assert!(!journal.flush_incoming(&mut disk, &modem, 1, || true));
    assert!(disk.trace.is_empty());
    assert!(journal.next_deadline().is_none());
}

#[test]
fn durable_intent_replay_never_yields_a_second_emission_reservation() {
    let mut journal = journal();
    let mut disk = Disk::default();
    let intent = gen_app_contract::telephony_request::IntentId::from_bytes([6; 16]).unwrap();
    let first = journal
        .prepare_identified(
            &mut disk,
            AppId::Messages,
            Some(intent),
            &request(),
            context(),
            4,
            || true,
        )
        .unwrap();
    assert!(matches!(first, bridge::Prepared::New(_)));
    disk.trace.clear();
    let second = journal
        .prepare_identified(
            &mut disk,
            AppId::Messages,
            Some(intent),
            &request(),
            context(),
            5,
            || true,
        )
        .unwrap();
    assert!(
        matches!(second,bridge::Prepared::Existing{id:found,state:State::Unknown} if found==id(1))
    );
    assert_eq!(disk.trace, ["existing-intent"]);
    assert_eq!(disk.states, [(id(1), State::InFlight)]);
}

#[test]
fn locked_receipt_acks_only_after_sealed_commit_and_has_no_private_notification() {
    let (mut modem, _) = received_modem();
    let mut journal = journal();
    journal.lock(false);
    let mut disk = Disk {
        fail_receive: true,
        ..Default::default()
    };
    journal.receive_sealed(&mut disk, &mut modem, 1, 0, || true);
    assert_eq!(modem.acks, 0);
    assert!(journal.take_notification().is_none());
    disk.fail_receive = false;
    let retry = journal.next_deadline().unwrap();
    journal.receive_sealed(&mut disk, &mut modem, 1, retry, || true);
    assert_eq!(disk.trace, ["received", "received", "sealed"]);
    assert_eq!(modem.acks, 1);
    assert!(journal.take_notification().is_none());
    assert!(journal.next_deadline().is_none());
}
#[test]
fn locked_sealed_commit_rechecks_epoch_before_modem_ack() {
    let (mut modem, _) = received_modem();
    let mut journal = journal();
    journal.lock(false);
    let current = Rc::new(Cell::new(true));
    let mut disk = Disk {
        current: Some(current.clone()),
        ..Default::default()
    };
    journal.receive_sealed(&mut disk, &mut modem, 1, 0, || current.get());
    assert_eq!(disk.trace, ["received", "sealed"]);
    assert_eq!(modem.acks, 0);
    assert!(journal.take_notification().is_none());
}

// Compile and exercise the exact production delivery worker, not a lookalike.
use bridge as journal;
#[path = "../../../kernel/src/service/connectivity/delivery.rs"]
mod delivery;
#[derive(Default)]
struct DeliveryDisk {
    trace: Vec<&'static str>,
    fail_segment: bool,
    current: Option<Rc<Cell<bool>>>,
    pending: Option<(JournalId, State)>,
    segment_utc: Vec<Option<u64>>,
    report_utc: Vec<Option<u64>>,
}
impl delivery::Store for DeliveryDisk {
    fn segment(&mut self, _: JournalId, _: gen_telephony::SegmentAccepted) -> Result<(), AppError> {
        self.trace.push("segment-commit");
        if let Some(c) = &self.current {
            c.set(false);
        }
        if self.fail_segment {
            Err(AppError::Storage)
        } else {
            Ok(())
        }
    }
    fn report(&mut self, _: [u8; 32], _: &[u8]) -> Result<(), AppError> {
        self.trace.push("report-commit");
        Ok(())
    }
    fn segment_at_utc(
        &mut self,
        id: JournalId,
        value: gen_telephony::SegmentAccepted,
        utc: Option<u64>,
    ) -> Result<(), AppError> {
        self.segment_utc.push(utc);
        self.segment(id, value)
    }
    fn report_at_utc(
        &mut self,
        sim: [u8; 32],
        tpdu: &[u8],
        utc: Option<u64>,
    ) -> Result<(), AppError> {
        self.report_utc.push(utc);
        self.report(sim, tpdu)
    }
    fn pending(&mut self) -> Result<Option<(JournalId, State)>, AppError> {
        Ok(self.pending)
    }
    fn commit(&mut self, _: JournalId, _: State) -> Result<(), AppError> {
        self.trace.push("journal-commit");
        if let Some(c) = &self.current {
            c.set(false);
        }
        Ok(())
    }
    fn acknowledged(&mut self, _: JournalId, _: State) -> Result<(), AppError> {
        assert_eq!(self.trace.last(), Some(&"journal-commit"));
        self.trace.push("delivery-ack");
        self.pending = None;
        Ok(())
    }
}
fn accepted_message(modem: &mut Modem) -> (gen_telephony::Telephony, MessageId) {
    use gen_telephony::*;
    let mut owner = Telephony::new();
    let sub = owner
        .insert_subscription(
            SimKind::Physical { slot: 0 },
            Capabilities {
                voice: true,
                sms: true,
                hold: false,
                ims: false,
                emergency: false,
            },
        )
        .unwrap();
    owner.unlock();
    owner.set_allowed(true);
    owner
        .apply(
            Event::Sim {
                subscription: sub,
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
                subscription: sub,
                modem_epoch: 1,
                enabled: true,
            },
            0,
        )
        .unwrap();
    owner
        .apply(
            Event::Registration {
                subscription: sub,
                modem_epoch: 1,
                state: Registration::Home,
            },
            0,
        )
        .unwrap();
    let (message, ticket) = owner
        .send_sms(
            sub,
            sms::encode_submit("123", "hello", Default::default()).unwrap(),
            0,
            100_000_000,
            modem,
        )
        .unwrap();
    owner
        .apply(
            Event::SmsAccepted {
                ticket,
                reference: 8,
            },
            1,
        )
        .unwrap();
    (owner, message)
}
#[test]
fn delivery_handoff_retains_segments_on_disk_failure_and_releases_submitted_only_after_commit() {
    let (mut modem, _) = received_modem();
    let (mut owner, message) = accepted_message(&mut modem);
    let mut journal = journal();
    let mut disk = Disk::default();
    let reservation = journal
        .prepare(&mut disk, AppId::Messages, &request(), context(), 1, || {
            true
        })
        .unwrap();
    journal.bind_message(reservation, message);
    let mut worker = delivery::Worker::new();
    worker.unlock();
    let mut store = DeliveryDisk {
        fail_segment: true,
        ..Default::default()
    };
    assert!(worker.poll(&mut store, &mut modem, &mut owner, &mut journal, 2, || true));
    assert!(owner.segment_acceptance().is_some());
    assert_eq!(journal.message_record(message), Some(id(1)));
    store.fail_segment = false;
    let retry = worker.next_deadline().unwrap();
    worker.poll(
        &mut store,
        &mut modem,
        &mut owner,
        &mut journal,
        retry,
        || true,
    );
    assert!(owner.segment_acceptance().is_none());
    journal.observe(&owner.snapshot());
    journal.flush(&mut disk, retry, || true);
    assert_eq!(journal.take_completed_message(), Some(message));
    owner.release_message(message).unwrap();
    assert!(owner.snapshot().messages.iter().all(Option::is_none));
    assert_eq!(store.trace, ["segment-commit", "segment-commit"]);
}
#[test]
fn delivery_update_is_acknowledged_only_after_journal_commit_and_current_epoch() {
    let (mut modem, _) = received_modem();
    let mut owner = gen_telephony::Telephony::new();
    let mut journal = journal();
    let mut worker = delivery::Worker::new();
    worker.unlock();
    let current = Rc::new(Cell::new(true));
    let mut store = DeliveryDisk {
        pending: Some((id(4), State::Delivered)),
        current: Some(current.clone()),
        ..Default::default()
    };
    worker.poll(&mut store, &mut modem, &mut owner, &mut journal, 0, || {
        current.get()
    });
    assert_eq!(store.trace, ["journal-commit"]);
    assert!(store.pending.is_some());
    current.set(true);
    store.current = None;
    worker.unlock();
    worker.poll(&mut store, &mut modem, &mut owner, &mut journal, 1, || true);
    assert_eq!(
        store.trace,
        ["journal-commit", "journal-commit", "delivery-ack"]
    );
    assert!(store.pending.is_none());
    worker.lock();
    assert!(worker.next_deadline().is_none());
}

#[test]
fn delivery_bridge_never_converts_uptime_or_revoked_utc_into_a_durable_timestamp() {
    use gen_hal::status::{QualifiedUtc, UtcProvenance};
    fn reading(seconds: u64, observed: u64, until: u64, generation: u64) -> QualifiedUtc {
        QualifiedUtc::new(
            seconds,
            observed,
            until,
            500,
            generation,
            UtcProvenance::AttestedRtc,
        )
        .unwrap()
    }
    fn report_modem() -> Modem {
        let wire = Rc::new(RefCell::new(Wire::default()));
        let mut at = AtBackend::new(
            Channel(wire.clone()),
            SubscriptionId::from_raw(1).unwrap(),
            1,
        )
        .unwrap();
        for bytes in [
            &b"+CMTI: \"SM\",7\r\n"[..],
            b"OK\r\n",
            b"+CPMS: 1,20,1,20,1,20\r\nOK\r\n",
            b"+CMGR: 0,,24\r\n0002040A912143658709621151214365006211512153650000\r\nOK\r\n",
        ] {
            wire.borrow_mut().rx.extend(bytes);
            for _ in 0..32 {
                at.poll();
            }
        }
        Modem {
            at,
            identity: true,
            acks: 0,
        }
    }
    const UTC: u64 = 1_700_000_000;
    let cases = [
        (
            1_000_000,
            Some(reading(UTC, 1_000_000, 10_000_000, 1)),
            Some(UTC),
        ),
        (2_000_000, None, None),
        (
            4_000_000,
            Some(reading(UTC + 2, 3_000_000, 4_000_000, 2)),
            None,
        ),
        (
            5_000_000,
            Some(reading(UTC - 1, 5_000_000, 10_000_000, 3)),
            None,
        ),
        (
            6_000_000,
            Some(reading(UTC + 10, 6_000_000, 10_000_000, 4)),
            Some(UTC + 10),
        ),
    ];
    let mut worker = delivery::Worker::new();
    for (now, qualified, expected) in cases {
        // A private lock must not erase the public clock rollback watermark.
        worker.lock();
        worker.unlock();
        let (mut modem, _) = received_modem();
        let (mut owner, message) = accepted_message(&mut modem);
        let mut journal = journal();
        let mut disk = Disk::default();
        let reservation = journal
            .prepare(&mut disk, AppId::Messages, &request(), context(), 1, || {
                true
            })
            .unwrap();
        journal.bind_message(reservation, message);
        let mut store = DeliveryDisk::default();
        assert!(worker.poll_qualified(
            &mut store,
            &mut modem,
            &mut owner,
            &mut journal,
            now,
            qualified,
            || true
        ));
        assert_eq!(store.segment_utc, [expected]);
        let mut report = report_modem();
        assert!(worker.poll_qualified(
            &mut store,
            &mut report,
            &mut owner,
            &mut journal,
            now + 1_000,
            qualified,
            || true
        ));
        assert_eq!(store.report_utc, [expected]);
        assert_eq!(
            report.acks, 1,
            "report receipt must be committed before ACK"
        );
        assert!(
            store
                .segment_utc
                .iter()
                .chain(&store.report_utc)
                .all(|value| *value != Some(now))
        );
    }
}

#[test]
fn terminal_outgoing_call_retires_only_after_its_durable_state() {
    let mut journal = journal();
    let mut disk = Disk::default();
    let reservation = journal
        .prepare(&mut disk, AppId::Messages, &request(), context(), 1, || {
            true
        })
        .unwrap();
    let call = gen_telephony::CallId::from_raw(8).unwrap();
    journal.bind_call(reservation, call);
    let mut snapshot = Snapshot::EMPTY;
    snapshot.calls[0] = Some(gen_telephony::Call {
        id: call,
        subscription: SubscriptionId::from_raw(1).unwrap(),
        state: gen_telephony::CallState::Ended,
        network_id: None,
        emergency: false,
    });
    journal.observe(&snapshot);
    assert_eq!(journal.take_completed_call(), None);
    journal.flush(&mut disk, 0, || true);
    assert_eq!(journal.take_completed_call(), Some(call));
    assert_eq!(journal.take_completed_call(), None);
}

#[test]
fn independent_durable_import_and_delivery_wake_notification_scanner() {
    let mut journal = journal();
    journal.imported(id(1));
    assert_eq!(journal.take_notification(), Some(id(1)));
    journal.delivery_committed(id(2), State::Failed);
    assert_eq!(journal.take_notification(), Some(id(2)));
    journal.delivery_committed(id(3), State::Delivered);
    assert_eq!(journal.take_notification(), None);
}
