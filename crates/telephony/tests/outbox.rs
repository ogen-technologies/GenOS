use gen_telephony::{
    outbox::{CAPACITY, TextOutbox},
    *,
};

#[derive(Default)]
struct Channel {
    commands: Vec<Command>,
    busy: bool,
    revoked: bool,
}
impl Backend for Channel {
    fn submit(&mut self, command: Command) -> Result<(), Error> {
        if self.busy {
            return Err(Error::Busy);
        }
        self.busy = true;
        self.commands.push(command);
        Ok(())
    }
    fn poll(&mut self) -> Option<Event> {
        None
    }
    fn revoke(&mut self, _: u64) -> Result<(), Error> {
        self.revoked = true;
        Ok(())
    }
}
fn fixture() -> (Telephony, SubscriptionId, Channel, TextOutbox) {
    let mut owner = Telephony::new();
    let id = owner
        .insert_subscription(
            SimKind::Physical { slot: 0 },
            Capabilities {
                sms: true,
                ..Default::default()
            },
        )
        .unwrap();
    owner.unlock();
    owner.set_allowed(true);
    for event in [
        Event::Sim {
            subscription: id,
            modem_epoch: 1,
            state: SimState::Ready,
            pin_remaining: None,
            puk_remaining: None,
        },
        Event::Radio {
            subscription: id,
            modem_epoch: 1,
            enabled: true,
        },
        Event::Registration {
            subscription: id,
            modem_epoch: 1,
            state: Registration::Home,
        },
    ] {
        owner.apply(event, 0).unwrap();
    }
    (owner, id, Channel::default(), TextOutbox::new())
}
#[test]
fn multipart_is_one_message_and_never_submits_next_segment_early() {
    let (mut owner, id, mut channel, mut queue) = fixture();
    let message = queue
        .submit(&mut owner, id, "+123", &"界".repeat(140), 0, 100)
        .unwrap();
    assert!(channel.commands.is_empty());
    assert_eq!(owner.snapshot().messages[0].unwrap().parts_total, 3);
    for part in 0..3 {
        assert_eq!(queue.progress(&mut owner, part * 10, &mut channel), Ok(1));
        assert_eq!(
            queue.progress(&mut owner, part * 10 + 1, &mut channel),
            Ok(0)
        );
        assert_eq!(channel.commands.len(), part as usize + 1);
        let command = channel.commands.last().unwrap();
        assert!(matches!(command.kind, CommandKind::SendSms { message: m, .. } if m == message));
        owner
            .apply(
                Event::SmsAccepted {
                    ticket: command.ticket,
                    reference: part as u8,
                },
                part * 10 + 2,
            )
            .unwrap();
        channel.busy = false;
        let m = owner.snapshot().messages[0].unwrap();
        assert_eq!(m.parts_submitted, part as u8 + 1);
        assert_eq!(
            m.state,
            if part == 2 {
                MessageState::Submitted
            } else {
                MessageState::Submitting
            }
        );
    }
    assert_eq!(queue.progress(&mut owner, 23, &mut channel), Ok(0));
    assert!(queue.is_empty());
}
#[test]
fn unknown_segment_outcome_erases_queue_without_retry() {
    let (mut owner, id, mut channel, mut queue) = fixture();
    queue
        .submit(&mut owner, id, "123", &"a".repeat(200), 0, 10)
        .unwrap();
    queue.progress(&mut owner, 1, &mut channel).unwrap();
    owner.tick(10).unwrap();
    channel.busy = false;
    queue.progress(&mut owner, 10, &mut channel).unwrap();
    assert_eq!(
        owner.snapshot().messages[0].unwrap().state,
        MessageState::Unknown
    );
    assert!(queue.is_empty());
    assert_eq!(channel.commands.len(), 1);
}
#[test]
fn a_busy_channel_does_not_consume_a_segment_and_queued_expiry_is_known_failure() {
    let (mut owner, id, mut channel, mut queue) = fixture();
    queue.submit(&mut owner, id, "123", "hello", 0, 10).unwrap();
    channel.busy = true;
    assert_eq!(queue.progress(&mut owner, 1, &mut channel), Ok(0));
    assert_eq!(queue.len(), 1);
    assert!(channel.commands.is_empty());
    queue.progress(&mut owner, 10, &mut channel).unwrap();
    assert!(queue.is_empty());
    assert_eq!(
        owner.snapshot().messages[0].unwrap().state,
        MessageState::Failed
    );
}
#[test]
fn lock_erases_pending_segments_and_preserves_uncertain_inflight_outcome() {
    let (mut owner, id, mut channel, mut queue) = fixture();
    queue
        .submit(&mut owner, id, "123", &"a".repeat(200), 0, 100)
        .unwrap();
    queue.progress(&mut owner, 1, &mut channel).unwrap();
    owner.lock();
    queue.progress(&mut owner, 2, &mut channel).unwrap();
    assert_eq!(
        owner.snapshot().messages[0].unwrap().state,
        MessageState::Unknown
    );
    assert!(queue.is_empty());
    owner.unlock();
    channel.busy = false;
    queue.progress(&mut owner, 3, &mut channel).unwrap();
    assert_eq!(channel.commands.len(), 1);
}
#[test]
fn durable_reference_leases_are_monotone_even_when_submission_is_cancelled() {
    let (mut owner, id, _, mut queue) = fixture();
    queue.restore_reference(Some(42)).unwrap();
    assert_eq!(
        queue.submit_reserved(&mut owner, id, "123", "", 42, 1, 100),
        Err(Error::Invalid)
    );
    assert_eq!(queue.next_reference(), Some(43));
    assert_eq!(
        queue.submit_reserved(&mut owner, id, "123", "hi", 42, 1, 100),
        Err(Error::Stale)
    );
    queue
        .submit_reserved(&mut owner, id, "123", "hi", 44, 1, 100)
        .unwrap();
    assert_eq!(queue.next_reference(), Some(45));
    assert_eq!(queue.restore_reference(Some(100)), Err(Error::Busy));
    queue.clear(&mut owner);
    assert_eq!(queue.restore_reference(Some(44)), Err(Error::Stale));
    queue.restore_reference(None).unwrap();
    assert_eq!(queue.restore_reference(Some(1)), Err(Error::Stale));
    assert_eq!(
        queue.submit_reserved(&mut owner, id, "123", "hello", u16::MAX, 2, 100),
        Err(Error::Stale)
    );
}
#[test]
fn quarantine_erases_queued_parts_and_keeps_the_inflight_outcome_unknown() {
    let (mut owner, id, mut channel, mut queue) = fixture();
    let started = queue
        .submit(&mut owner, id, "123", &"a".repeat(200), 0, 100)
        .unwrap();
    let unsent = queue
        .submit(&mut owner, id, "123", "not sent", 0, 100)
        .unwrap();
    queue.progress(&mut owner, 1, &mut channel).unwrap();
    owner.revoke_backend(&mut channel).unwrap();
    queue.clear(&mut owner);
    assert!(queue.is_empty());
    assert_eq!(queue.next_deadline(), None);
    let state = owner.snapshot();
    assert_eq!(
        state
            .messages
            .iter()
            .flatten()
            .find(|m| m.id == started)
            .unwrap()
            .state,
        MessageState::Unknown
    );
    assert_eq!(
        state
            .messages
            .iter()
            .flatten()
            .find(|m| m.id == unsent)
            .unwrap()
            .state,
        MessageState::Failed
    );
    owner.set_allowed(true);
    assert_eq!(queue.progress(&mut owner, 2, &mut channel), Ok(0));
    assert_eq!(channel.commands.len(), 1);
}
#[test]
fn memory_capacity_reference_exhaustion_and_clock_rollback_are_bounded() {
    let (mut owner, id, mut channel, mut queue) = fixture();
    for _ in 0..CAPACITY {
        queue
            .submit(&mut owner, id, "123", "hello", 5, 100)
            .unwrap();
    }
    assert_eq!(
        queue.submit(&mut owner, id, "123", "hello", 5, 100),
        Err(Error::Busy)
    );
    assert!(core::mem::size_of::<TextOutbox>() < 7 * 1024);
    assert_eq!(
        queue.progress(&mut owner, 4, &mut channel),
        Err(Error::Invalid)
    );
    assert!(queue.is_empty());
    assert!(channel.revoked);
    owner.unlock();
    owner.set_allowed(true);
    assert!(owner.modem_reinit_required());
    assert!(!owner.snapshot().allowed);
    // The reference-exhaustion check uses a new admitted service. A clock
    // rollback requires modem reinitialization, not just a permission toggle.
    let (mut owner, id, _, _) = fixture();
    let mut last = TextOutbox::with_reference(u16::MAX);
    last.submit(&mut owner, id, "123", "hello", 5, 100).unwrap();
    assert_eq!(last.next_reference(), None);
    assert_eq!(
        last.submit(&mut owner, id, "123", "hello", 5, 100),
        Err(Error::Exhausted)
    );
}

#[test]
fn failed_durable_admission_cancels_only_unstarted_message() {
    let (mut owner, sub, mut backend, mut queue) = fixture();
    let first = queue.submit(&mut owner, sub, "123", "one", 0, 100).unwrap();
    let second = queue.submit(&mut owner, sub, "123", "two", 0, 100).unwrap();
    assert!(backend.commands.is_empty());
    queue.cancel_queued(&mut owner, second).unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(
        owner
            .snapshot()
            .messages
            .iter()
            .flatten()
            .find(|m| m.id == second)
            .unwrap()
            .state,
        MessageState::Failed
    );
    queue.progress(&mut owner, 1, &mut backend).unwrap();
    assert_eq!(backend.commands.len(), 1);
    assert!(matches!(backend.commands[0].kind,CommandKind::SendSms{message,..} if message==first));
    assert_eq!(queue.cancel_queued(&mut owner, first), Err(Error::Busy));
    assert_eq!(queue.len(), 1);
}

#[test]
fn report_flag_is_explicit_and_consistent_for_every_segment() {
    for reports in [false, true] {
        let (mut owner, id, mut channel, mut outbox) = fixture();
        outbox
            .submit_reserved_with_reports(
                &mut owner,
                id,
                "123",
                &"a".repeat(400),
                7,
                reports,
                0,
                100,
            )
            .unwrap();
        for n in 0..3 {
            outbox.progress(&mut owner, n, &mut channel).unwrap();
            let command = channel.commands.last().unwrap();
            let CommandKind::SendSms { tpdu: pdu, .. } = &command.kind else {
                panic!("SMS command")
            };
            assert_eq!(pdu.as_bytes()[0] & 0x20 != 0, reports);
            owner
                .apply(
                    Event::SmsAccepted {
                        ticket: command.ticket,
                        reference: n as u8,
                    },
                    n,
                )
                .unwrap();
            channel.busy = false;
        }
    }
    let (mut owner, id, mut channel, mut outbox) = fixture();
    outbox
        .submit(&mut owner, id, "123", "no clock proof", 0, 100)
        .unwrap();
    outbox.progress(&mut owner, 1, &mut channel).unwrap();
    let CommandKind::SendSms { tpdu: pdu, .. } = &channel.commands[0].kind else {
        panic!("SMS command")
    };
    assert_eq!(pdu.as_bytes()[0] & 0x20, 0);
}
