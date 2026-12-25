use gen_telephony::*;
use std::collections::VecDeque;

#[derive(Default)]
struct BackendLog {
    commands: Vec<Command>,
    events: VecDeque<Event>,
    fail: Option<Error>,
    revoked: Vec<u64>,
    voice_revocation: Option<Result<VoiceRevocation, Error>>,
}
impl Backend for BackendLog {
    fn submit(&mut self, command: Command) -> Result<(), Error> {
        if let Some(error) = self.fail.take() {
            return Err(error);
        }
        self.commands.push(command);
        Ok(())
    }
    fn poll(&mut self) -> Option<Event> {
        self.events.pop_front()
    }
    fn revoke(&mut self, epoch: u64) -> Result<(), Error> {
        self.revoked.push(epoch);
        Ok(())
    }
    fn revoke_voice(&mut self, epoch: u64) -> Result<VoiceRevocation, Error> {
        if let Some(result) = self.voice_revocation.take() {
            return result;
        }
        self.revoke(epoch)?;
        Ok(VoiceRevocation::FullModem)
    }
}
fn fixture() -> (Telephony, SubscriptionId, BackendLog) {
    let mut owner = Telephony::new();
    let id = owner
        .insert_subscription(
            SimKind::Physical { slot: 0 },
            Capabilities {
                voice: true,
                sms: true,
                hold: true,
                ims: true,
                emergency: true,
            },
        )
        .unwrap();
    (owner, id, BackendLog::default())
}
fn ready(owner: &mut Telephony, id: SubscriptionId) {
    owner.unlock();
    owner.set_allowed(true);
    let epoch = owner.snapshot().modem_epoch;
    owner
        .apply(
            Event::Sim {
                subscription: id,
                modem_epoch: epoch,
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
                modem_epoch: epoch,
                enabled: true,
            },
            0,
        )
        .unwrap();
    owner
        .apply(
            Event::Registration {
                subscription: id,
                modem_epoch: epoch,
                state: Registration::Home,
            },
            0,
        )
        .unwrap();
}
#[test]
fn forty_submitted_messages_release_execution_slots_without_delivery_reports() {
    let (mut owner, id, mut backend) = fixture();
    ready(&mut owner, id);
    let mut archived = Vec::new();
    for n in 0..40 {
        let (message, ticket) = owner
            .send_sms(
                id,
                sms::encode_submit("123", "message", Default::default()).unwrap(),
                n,
                100,
                &mut backend,
            )
            .unwrap();
        owner
            .apply(
                Event::SmsAccepted {
                    ticket,
                    reference: (n % 3) as u8,
                },
                n,
            )
            .unwrap();
        assert_eq!(
            owner
                .snapshot()
                .messages
                .iter()
                .flatten()
                .find(|m| m.id == message)
                .unwrap()
                .state,
            MessageState::Submitted
        );
        assert_eq!(owner.release_message(message), Err(Error::Busy));
        let segment = owner.segment_acceptance().unwrap();
        assert_eq!(
            (
                segment.message,
                segment.part,
                segment.total,
                segment.reference
            ),
            (message, 1, 1, (n % 3) as u8)
        );
        archived.push(segment); // durable-owner simulation, separate from execution
        owner.acknowledge_segment_acceptance(segment).unwrap();
        owner.release_message(message).unwrap();
        assert_eq!(
            owner.apply(
                Event::SmsAccepted {
                    ticket,
                    reference: 9
                },
                n
            ),
            Err(Error::Stale)
        );
    }
    assert_eq!(archived.len(), 40);
    assert!(owner.snapshot().messages.iter().all(Option::is_none));
    assert!(
        archived
            .windows(2)
            .all(|pair| pair[0].ticket.operation != pair[1].ticket.operation)
    );
    assert_eq!(owner.segment_acceptance(), None);
}
#[test]
fn radio_and_pin_results_survive_until_consumed_including_timeout_and_revocation() {
    let (mut owner, id, mut backend) = fixture();
    ready(&mut owner, id);
    let radio = owner.set_radio(id, false, 1, 100, &mut backend).unwrap();
    owner
        .apply(
            Event::Completed {
                ticket: radio,
                result: Err(Error::Rejected),
            },
            2,
        )
        .unwrap();
    assert_eq!(owner.operation_outcome(radio), Some(Err(Error::Rejected)));
    owner.acknowledge_operation_outcome(radio).unwrap();
    assert_eq!(owner.operation_outcome(radio), None);
    let query = owner.query(id, 3, 2, &mut backend).unwrap();
    owner.tick(5).unwrap();
    assert_eq!(owner.operation_outcome(query), Some(Err(Error::Timeout)));
    let query2 = owner.query(id, 6, 100, &mut backend).unwrap();
    owner.revoke_backend(&mut backend).unwrap();
    assert_eq!(
        owner.operation_outcome(query2),
        Some(Err(Error::OutcomeUnknown))
    );
    assert_eq!(owner.operation_outcome(query), Some(Err(Error::Timeout)));
    assert_eq!(
        owner.apply(
            Event::Completed {
                ticket: query2,
                result: Ok(())
            },
            7
        ),
        Err(Error::Stale)
    );
}
#[test]
fn first_unlock_and_real_sim_registration_gate_dialling() {
    let (mut s, id, mut b) = fixture();
    assert_eq!(
        s.dial(id, DialNumber::new("123").unwrap(), 0, 100, &mut b),
        Err(Error::Locked)
    );
    s.unlock();
    s.set_allowed(true);
    assert_eq!(
        s.dial(id, DialNumber::new("123").unwrap(), 0, 100, &mut b),
        Err(Error::SimLocked)
    );
    s.apply(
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
    assert_eq!(
        s.dial(id, DialNumber::new("123").unwrap(), 0, 100, &mut b),
        Err(Error::NoService)
    );
    assert!(b.commands.is_empty());
    ready(&mut s, id);
    s.dial(id, DialNumber::new("123").unwrap(), 0, 100, &mut b)
        .unwrap();
    assert_eq!(b.commands.len(), 1);
    assert_eq!(s.snapshot().calls[0].unwrap().state, CallState::Dialling);
}
#[test]
fn unrelated_call_observation_cannot_complete_a_pending_answer() {
    let (mut s, id, mut b) = fixture();
    ready(&mut s, id);
    s.apply(
        Event::IncomingCall {
            subscription: id,
            modem_epoch: 1,
            network_id: 4,
        },
        1,
    )
    .unwrap();
    let call = s.snapshot().calls[0].unwrap().id;
    s.call_action(call, CallAction::Answer, 1, 100, &mut b)
        .unwrap();
    s.apply(
        Event::CallChanged {
            subscription: id,
            modem_epoch: 1,
            call,
            state: CallState::Incoming,
            network_id: Some(4),
        },
        2,
    )
    .unwrap();
    assert_eq!(
        s.call_action(call, CallAction::Answer, 2, 100, &mut b),
        Err(Error::Busy)
    );
    assert_eq!(s.next_deadline(), Some(101));
    assert_eq!(s.poll(&mut b, 1, 1), Err(Error::Invalid));
    assert!(!b.revoked.is_empty());
}
#[test]
fn public_calls_redacts_network_identity_and_tracks_pending_under_lock() {
    let (mut owner, id, mut backend) = fixture();
    assert!(!owner.public_calls().allowed);
    ready(&mut owner, id);
    owner.lock();
    owner
        .apply(
            Event::IncomingCall {
                subscription: id,
                modem_epoch: 1,
                network_id: 123,
            },
            1,
        )
        .unwrap();
    let call = owner.snapshot().calls[0].unwrap().id;
    let public = owner.public_calls();
    assert!(public.allowed);
    assert!(owner.snapshot().locked);
    assert_eq!(public.calls[0].unwrap().call.network_id, None);
    owner
        .call_action(call, CallAction::Answer, 2, 100, &mut backend)
        .unwrap();
    assert!(
        owner
            .public_calls()
            .calls
            .iter()
            .flatten()
            .any(|entry| entry.call.id == call && entry.pending)
    );
    owner
        .apply(
            Event::CallChanged {
                subscription: id,
                modem_epoch: 1,
                call,
                state: CallState::Active,
                network_id: Some(123),
            },
            3,
        )
        .unwrap();
    assert!(
        !owner
            .public_calls()
            .calls
            .iter()
            .flatten()
            .any(|entry| entry.call.id == call && entry.pending)
    );
}
#[test]
fn voice_revocation_does_not_wait_behind_a_pending_dial() {
    let (mut owner, id, mut backend) = fixture();
    ready(&mut owner, id);
    let (call, ticket) = owner
        .dial(id, DialNumber::new("123").unwrap(), 1, 100, &mut backend)
        .unwrap();
    assert!(owner.next_deadline().is_some());
    owner.revoke_voice(&mut backend).unwrap();
    assert!(owner.next_deadline().is_none());
    assert!(!owner.snapshot().allowed);
    assert!(owner.snapshot().reconciliation_required);
    assert_eq!(
        owner
            .snapshot()
            .calls
            .iter()
            .flatten()
            .find(|c| c.id == call)
            .unwrap()
            .state,
        CallState::Unknown
    );
    assert_eq!(backend.revoked, [1]);
    assert_eq!(
        owner.apply(
            Event::Completed {
                ticket,
                result: Ok(())
            },
            2
        ),
        Err(Error::Stale)
    );
}
#[test]
fn incoming_answer_and_end_in_one_poll_retain_facts_until_durable_retirement() {
    let (mut owner, id, mut backend) = fixture();
    ready(&mut owner, id);
    // Stable IDs start with subscription 1, then the first incoming call 2.
    let call = CallId::from_raw(2).unwrap();
    backend.events.extend([
        Event::IncomingCall {
            subscription: id,
            modem_epoch: 1,
            network_id: 10,
        },
        Event::CallChanged {
            subscription: id,
            modem_epoch: 1,
            call,
            state: CallState::Active,
            network_id: Some(10),
        },
        Event::CallChanged {
            subscription: id,
            modem_epoch: 1,
            call,
            state: CallState::Ended,
            network_id: Some(10),
        },
    ]);
    assert_eq!(owner.poll(&mut backend, 1, 16), Ok(3));
    assert_eq!(
        owner.incoming_calls()[0],
        Some(IncomingCallFacts {
            call,
            answered: true,
            modem_epoch: 1
        })
    );
    owner.lock();
    assert!(owner.incoming_calls()[0].unwrap().answered);
    owner.modem_reset().unwrap();
    assert_eq!(
        owner.apply(
            Event::CallChanged {
                subscription: id,
                modem_epoch: 1,
                call,
                state: CallState::Incoming,
                network_id: Some(10)
            },
            2
        ),
        Err(Error::Stale)
    );
    assert!(owner.incoming_calls()[0].unwrap().answered);
    owner.retire_incoming_call(call).unwrap();
    assert!(owner.incoming_calls()[0].is_none());
}
#[test]
fn unjournaled_ended_incoming_calls_are_never_overwritten() {
    let (mut owner, id, mut backend) = fixture();
    ready(&mut owner, id);
    let mut calls = Vec::new();
    for network in 1..=MAX_CALLS as u32 {
        owner
            .apply(
                Event::IncomingCall {
                    subscription: id,
                    modem_epoch: 1,
                    network_id: network,
                },
                1,
            )
            .unwrap();
        let call = owner
            .snapshot()
            .calls
            .iter()
            .flatten()
            .find(|c| c.network_id == Some(network))
            .unwrap()
            .id;
        calls.push(call);
        assert_eq!(owner.retire_incoming_call(call), Err(Error::Busy));
        owner
            .apply(
                Event::CallChanged {
                    subscription: id,
                    modem_epoch: 1,
                    call,
                    state: CallState::Ended,
                    network_id: Some(network),
                },
                1,
            )
            .unwrap();
    }
    assert_eq!(
        owner.apply(
            Event::IncomingCall {
                subscription: id,
                modem_epoch: 1,
                network_id: 9
            },
            1
        ),
        Err(Error::Bounds)
    );
    assert_eq!(
        owner.dial(id, DialNumber::new("123").unwrap(), 1, 100, &mut backend),
        Err(Error::Bounds)
    );
    owner.retire_incoming_call(calls[0]).unwrap();
    owner
        .apply(
            Event::IncomingCall {
                subscription: id,
                modem_epoch: 1,
                network_id: 9,
            },
            1,
        )
        .unwrap();
    assert_eq!(owner.incoming_calls().iter().flatten().count(), MAX_CALLS);
    assert!(owner.incoming_calls().iter().flatten().all(|f| !f.answered));
}
#[test]
fn pin_is_not_optimistically_unlocked_and_attempts_come_from_card() {
    let (mut s, id, mut b) = fixture();
    s.unlock();
    s.apply(
        Event::Sim {
            subscription: id,
            modem_epoch: 1,
            state: SimState::PinRequired,
            pin_remaining: Some(3),
            puk_remaining: None,
        },
        0,
    )
    .unwrap();
    let ticket = s
        .unlock_pin(id, SecretDigits::pin("1234").unwrap(), 0, 100, &mut b)
        .unwrap();
    assert_eq!(
        s.snapshot().subscriptions[0].unwrap().pin_remaining,
        Some(3)
    );
    assert_eq!(
        s.unlock_pin(id, SecretDigits::pin("1234").unwrap(), 0, 100, &mut b),
        Err(Error::Busy)
    );
    s.apply(
        Event::Completed {
            ticket,
            result: Ok(()),
        },
        1,
    )
    .unwrap();
    assert_eq!(
        s.snapshot().subscriptions[0].unwrap().sim,
        SimState::PinRequired
    );
    s.apply(
        Event::Sim {
            subscription: id,
            modem_epoch: 1,
            state: SimState::Ready,
            pin_remaining: Some(3),
            puk_remaining: None,
        },
        1,
    )
    .unwrap();
    assert_eq!(s.snapshot().subscriptions[0].unwrap().sim, SimState::Ready);
}
#[test]
fn incoming_call_after_lock_preserves_reachability_without_private_projection() {
    let (mut s, id, mut b) = fixture();
    ready(&mut s, id);
    s.lock();
    s.apply(
        Event::IncomingCall {
            subscription: id,
            modem_epoch: 1,
            network_id: 4,
        },
        1,
    )
    .unwrap();
    let call = s.snapshot().calls[0].unwrap();
    assert_eq!(call.state, CallState::Incoming);
    let ticket = s
        .call_action(call.id, CallAction::Answer, 1, 100, &mut b)
        .unwrap();
    s.apply(
        Event::Completed {
            ticket,
            result: Ok(()),
        },
        2,
    )
    .unwrap();
    assert_eq!(s.snapshot().calls[0].unwrap().state, CallState::Incoming);
    s.apply(
        Event::CallChanged {
            subscription: id,
            modem_epoch: 1,
            call: call.id,
            state: CallState::Active,
            network_id: Some(4),
        },
        2,
    )
    .unwrap();
    assert_eq!(
        s.call_action(call.id, CallAction::Hold, 2, 100, &mut b),
        Err(Error::Locked)
    );
    s.call_action(call.id, CallAction::Hangup, 2, 100, &mut b)
        .unwrap();
    assert_eq!(s.snapshot().calls[0].unwrap().state, CallState::Active);
}
#[test]
fn duplicate_ring_does_not_allocate_another_call() {
    let (mut s, id, _) = fixture();
    ready(&mut s, id);
    let e = Event::IncomingCall {
        subscription: id,
        modem_epoch: 1,
        network_id: 7,
    };
    s.apply(e, 0).unwrap();
    let before = s.snapshot();
    s.apply(e, 0).unwrap();
    assert_eq!(s.snapshot(), before);
}
#[test]
fn missing_card_and_modem_epochs_reject_stale_events() {
    let (mut s, id, mut b) = fixture();
    ready(&mut s, id);
    let (call, ticket) = s
        .dial(id, DialNumber::new("123").unwrap(), 0, 100, &mut b)
        .unwrap();
    s.modem_reset().unwrap();
    assert_eq!(
        s.apply(
            Event::Completed {
                ticket,
                result: Ok(())
            },
            1
        ),
        Err(Error::Stale)
    );
    assert_eq!(s.snapshot().calls[0].unwrap().state, CallState::Unknown);
    s.remove_subscription(id).unwrap();
    let replacement = s
        .insert_subscription(SimKind::Physical { slot: 0 }, Capabilities::default())
        .unwrap();
    assert_ne!(replacement, id);
    assert_eq!(
        s.apply(
            Event::CallChanged {
                subscription: id,
                modem_epoch: 2,
                call,
                state: CallState::Active,
                network_id: None
            },
            1
        ),
        Err(Error::Stale)
    );
}
#[test]
fn sms_timeout_is_unknown_never_automatically_retried() {
    let (mut s, id, mut b) = fixture();
    ready(&mut s, id);
    let pdu = sms::encode_submit("+33612345678", "test", sms::SubmitOptions::default()).unwrap();
    let (message, ticket) = s.send_sms(id, pdu, 1, 9, &mut b).unwrap();
    assert_eq!(s.next_deadline(), Some(10));
    s.tick(9).unwrap();
    assert_eq!(
        s.snapshot().messages[0].unwrap().state,
        MessageState::Submitting
    );
    s.tick(10).unwrap();
    assert_eq!(
        s.snapshot().messages[0].unwrap().state,
        MessageState::Unknown
    );
    assert_eq!(s.release_message(message), Err(Error::Busy));
    assert_eq!(
        s.apply(
            Event::SmsAccepted {
                ticket,
                reference: 3
            },
            11
        ),
        Err(Error::Stale)
    );
    s.poll(&mut b, 1000, 16).unwrap();
    assert_eq!(b.commands.len(), 1);
    s.apply(
        Event::Delivery {
            subscription: id,
            modem_epoch: 1,
            message,
            delivered: true,
        },
        1001,
    )
    .unwrap();
    assert_eq!(
        s.snapshot().messages[0].unwrap().state,
        MessageState::Delivered
    );
}
#[test]
fn only_explicit_sms_acceptance_counts_as_submitted() {
    let (mut s, id, mut b) = fixture();
    ready(&mut s, id);
    let pdu = sms::encode_submit("123", "body", sms::SubmitOptions::default()).unwrap();
    let (_, ticket) = s.send_sms(id, pdu, 0, 100, &mut b).unwrap();
    assert_eq!(
        s.apply(
            Event::Completed {
                ticket,
                result: Ok(())
            },
            1
        ),
        Err(Error::Invalid)
    );
    assert_eq!(
        s.snapshot().messages[0].unwrap().state,
        MessageState::Submitting
    );
    s.apply(
        Event::SmsAccepted {
            ticket,
            reference: 13,
        },
        2,
    )
    .unwrap();
    assert_eq!(
        s.snapshot().messages[0].unwrap().state,
        MessageState::Submitted
    );
}
#[test]
fn submit_rejected_before_io_does_not_create_outbox_or_call() {
    let (mut s, id, mut b) = fixture();
    ready(&mut s, id);
    b.fail = Some(Error::Unavailable);
    assert_eq!(
        s.dial(id, DialNumber::new("123").unwrap(), 0, 100, &mut b),
        Err(Error::Unavailable)
    );
    assert!(s.snapshot().calls.iter().all(Option::is_none));
    assert_eq!(s.next_deadline(), None);
}
#[test]
fn revoke_forwards_to_backend_and_blocks_new_calls() {
    let (mut s, id, mut b) = fixture();
    ready(&mut s, id);
    s.revoke_backend(&mut b).unwrap();
    assert_eq!(b.revoked, vec![1]);
    assert!(s.snapshot().reconciliation_required);
    assert_eq!(
        s.dial(id, DialNumber::new("123").unwrap(), 0, 100, &mut b),
        Err(Error::Forbidden)
    );
}
#[test]
fn complete_revocation_survives_policy_sync_and_rejects_all_late_facts() {
    let (mut owner, id, mut backend) = fixture();
    ready(&mut owner, id);
    owner.set_defaults(Some(id), Some(id), Some(id)).unwrap();
    owner
        .apply(
            Event::Sim {
                subscription: id,
                modem_epoch: 1,
                state: SimState::Ready,
                pin_remaining: Some(3),
                puk_remaining: Some(10),
            },
            0,
        )
        .unwrap();
    let (message, ticket) = owner
        .send_sms(
            id,
            sms::encode_submit("123", "pending", Default::default()).unwrap(),
            1,
            100,
            &mut backend,
        )
        .unwrap();
    owner
        .apply(
            Event::IncomingCall {
                subscription: id,
                modem_epoch: 1,
                network_id: 18,
            },
            2,
        )
        .unwrap();
    let call = owner.snapshot().calls[0].unwrap().id;
    owner
        .apply(
            Event::CallChanged {
                subscription: id,
                modem_epoch: 1,
                call,
                state: CallState::Active,
                network_id: Some(18),
            },
            2,
        )
        .unwrap();
    let incoming = owner.incoming_calls();
    owner.revoke_backend(&mut backend).unwrap();
    assert_eq!(backend.revoked, [1]);
    let revoked = owner.snapshot();
    assert_eq!(revoked.modem_epoch, 2);
    assert!(owner.modem_reinit_required());
    assert!(!revoked.allowed);
    assert!(revoked.reconciliation_required);
    let subscription = revoked.subscriptions[0].unwrap();
    assert_eq!(subscription.id, id);
    assert_eq!(subscription.sim, SimState::Unknown);
    assert_eq!(subscription.registration, Registration::Unknown);
    assert_eq!(subscription.pin_remaining, None);
    assert_eq!(subscription.puk_remaining, None);
    assert!(!subscription.radio_enabled);
    assert_eq!(revoked.default_voice, Some(id));
    assert_eq!(revoked.default_sms, Some(id));
    assert_eq!(revoked.default_data, Some(id));
    assert_eq!(revoked.messages[0].unwrap().id, message);
    assert_eq!(revoked.messages[0].unwrap().state, MessageState::Unknown);
    assert_eq!(revoked.calls[0].unwrap().state, CallState::Unknown);
    assert_eq!(revoked.calls[0].unwrap().network_id, None);
    assert_eq!(owner.incoming_calls(), incoming);
    assert!(incoming[0].unwrap().answered);
    assert_eq!(owner.next_deadline(), None);

    // Exactly the permission reapplication that follows revoke_voice in the
    // supervisor: neither repeated policy updates nor unlock readmit a modem.
    for _ in 0..3 {
        owner.set_allowed(true);
        owner.set_allowed(false);
    }
    assert_eq!(owner.snapshot(), revoked);
    owner.lock();
    owner.unlock();
    owner.set_allowed(true);
    assert!(!owner.snapshot().allowed);
    assert_eq!(owner.snapshot().modem_epoch, 2);
    for epoch in [1, 2] {
        for event in [
            Event::Sim {
                subscription: id,
                modem_epoch: epoch,
                state: SimState::Ready,
                pin_remaining: Some(3),
                puk_remaining: Some(10),
            },
            Event::Registration {
                subscription: id,
                modem_epoch: epoch,
                state: Registration::Home,
            },
            Event::Radio {
                subscription: id,
                modem_epoch: epoch,
                enabled: true,
            },
            Event::CallChanged {
                subscription: id,
                modem_epoch: epoch,
                call,
                state: CallState::Active,
                network_id: Some(18),
            },
            Event::IncomingCall {
                subscription: id,
                modem_epoch: epoch,
                network_id: 19,
            },
        ] {
            assert_eq!(owner.apply(event, 3), Err(Error::Stale));
        }
    }
    let event = Event::SmsAccepted {
        ticket,
        reference: 7,
    };
    assert_eq!(owner.apply(event, 3), Err(Error::Stale));
    backend.events.push_back(event);
    assert_eq!(
        owner.query(id, 3, 100, &mut backend),
        Err(Error::Unavailable)
    );
    assert_eq!(
        owner.set_radio(id, false, 3, 100, &mut backend),
        Err(Error::Unavailable)
    );
    assert_eq!(owner.poll(&mut backend, 3, 16), Err(Error::Unavailable));
    assert_eq!(backend.events.len(), 1);
    assert_eq!(backend.commands.len(), 1);
    assert_eq!(owner.incoming_calls(), incoming);
}
#[test]
fn isolated_voice_revocation_keeps_observed_cellular_facts_and_sms_usable() {
    let (mut owner, id, mut backend) = fixture();
    ready(&mut owner, id);
    let (_, ticket) = owner
        .dial(id, DialNumber::new("123").unwrap(), 1, 100, &mut backend)
        .unwrap();
    backend.voice_revocation = Some(Ok(VoiceRevocation::Isolated));
    let before = owner.snapshot();
    owner.revoke_voice(&mut backend).unwrap();
    assert!(!owner.modem_reinit_required());
    owner.set_allowed(true);
    let after = owner.snapshot();
    assert!(after.allowed);
    assert_eq!(after.modem_epoch, before.modem_epoch);
    assert_eq!(after.subscriptions, before.subscriptions);
    assert_eq!(after.calls[0].unwrap().state, CallState::Unknown);
    assert_eq!(
        owner.apply(
            Event::Completed {
                ticket,
                result: Ok(())
            },
            2
        ),
        Err(Error::Stale)
    );
    owner
        .send_sms(
            id,
            sms::encode_submit("123", "still admitted", Default::default()).unwrap(),
            2,
            100,
            &mut backend,
        )
        .unwrap();
    assert!(backend.revoked.is_empty());
    assert_eq!(backend.commands.len(), 2);
}
#[test]
fn failed_voice_revocation_quarantines_modem_even_if_cellular_policy_stays_allowed() {
    let (mut owner, id, mut backend) = fixture();
    ready(&mut owner, id);
    backend.voice_revocation = Some(Err(Error::Unavailable));
    assert_eq!(owner.revoke_voice(&mut backend), Err(Error::Unavailable));
    assert_eq!(backend.revoked, [1]);
    assert!(owner.modem_reinit_required());
    owner.set_allowed(true);
    assert!(!owner.snapshot().allowed);
    assert_eq!(owner.snapshot().modem_epoch, 2);
    assert_eq!(
        owner.snapshot().subscriptions[0].unwrap().sim,
        SimState::Unknown
    );
}
#[test]
fn clock_rollback_closes_authority_and_preserves_uncertainty() {
    let (mut s, id, mut b) = fixture();
    ready(&mut s, id);
    s.dial(id, DialNumber::new("123").unwrap(), 10, 100, &mut b)
        .unwrap();
    assert_eq!(s.tick(9), Err(Error::Invalid));
    assert!(!s.snapshot().allowed);
    assert_eq!(s.snapshot().calls[0].unwrap().state, CallState::Unknown);
}
#[test]
fn defaults_never_silently_switch_when_sim_is_removed() {
    let (mut s, id, _) = fixture();
    s.unlock();
    let other = s
        .insert_subscription(SimKind::Esim { slot: 1, port: 0 }, Capabilities::default())
        .unwrap();
    s.set_defaults(Some(id), Some(id), Some(other)).unwrap();
    s.remove_subscription(id).unwrap();
    assert_eq!(s.snapshot().default_voice, None);
    assert_eq!(s.snapshot().default_sms, None);
    assert_eq!(s.snapshot().default_data, Some(other));
}
#[test]
fn backend_poll_and_memory_are_bounded() {
    let (mut s, id, mut b) = fixture();
    ready(&mut s, id);
    for _ in 0..20 {
        b.events.push_back(Event::Radio {
            subscription: id,
            modem_epoch: 1,
            enabled: true,
        });
    }
    assert_eq!(s.poll(&mut b, 0, 3).unwrap(), 3);
    assert_eq!(b.events.len(), 17);
    assert_eq!(s.poll(&mut b, 0, usize::MAX).unwrap(), MAX_OPERATIONS);
    assert!(core::mem::size_of::<Telephony>() < 8192);
}
#[test]
fn command_debug_omits_pin_and_dialled_number() {
    assert!(!format!("{:?}", SecretDigits::pin("951753").unwrap()).contains("951753"));
    assert!(!format!("{:?}", DialNumber::new("+33612345678").unwrap()).contains("33612345678"));
    assert!(DialNumber::new("123;ATH").is_err());
    assert!(SecretDigits::pin("123\r").is_err());
}
