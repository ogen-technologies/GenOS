use gen_app_contract::{
    AppError, AppId, AppInstanceId, Mode, Resource, Rule, Subject, Text, telephony_request::Request,
};
use gen_apps::ApplicationManager;
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::Runtime;

struct Disk(Vec<[u8; SECTOR_SIZE]>);
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_sector(&mut self, n: u64, bytes: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *bytes = *self.0.get(n as usize).ok_or(DeviceError::Bounds)?;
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
fn fixture() -> (Runtime<Disk>, ApplicationManager) {
    let mut runtime = Runtime::format(Disk(vec![[0; SECTOR_SIZE]; 8192])).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .provision(&mut manager, &mut b"test password".to_vec(), 0)
        .unwrap();
    runtime.warm_telephony_requests().unwrap();
    (runtime, manager)
}
// These admission-only tests have no modem actor; releasing the handoff
// explicitly models abandonment after inspecting the admitted request.
fn take_and_release(
    runtime: &mut Runtime<Disk>,
    manager: &mut ApplicationManager,
    now: u64,
) -> Result<Option<gen_runtime::telephony::Submission>, AppError> {
    let submission = runtime.take_telephony_request(manager, now)?;
    if let Some(submission) = &submission {
        runtime.release_telephony_handoff(submission.id);
    }
    Ok(submission)
}
fn grant(
    manager: &mut ApplicationManager,
    subject: Subject,
    resources: &[Resource],
    mode: Mode,
    now: u64,
) {
    for resource in resources {
        manager
            .trusted_policy_mut()
            .set_rule(subject, *resource, Rule::new(mode, None), now)
            .unwrap();
    }
}
fn dial() -> Request {
    Request::Dial {
        number: Text::literal("0123456789"),
    }
}
const CALLS: &[Resource] = &[Resource::Calls, Resource::Cellular, Resource::Microphone];
const SMS: &[Resource] = &[Resource::MessagesSend, Resource::Cellular];
fn sms() -> Request {
    Request::Sms {
        number: Text::literal("12345"),
        text: Text::literal("private message"),
    }
}

#[test]
fn continuation_keeps_one_shot_for_its_operation_without_authorizing_a_second_message() {
    let (mut runtime, mut manager) = fixture();
    let instance = manager.launch(AppId::Messages, 1).unwrap();
    grant(&mut manager, Subject::Messages, SMS, Mode::Once, 1);
    runtime
        .submit_telephony_request(&mut manager, instance, sms(), 1)
        .unwrap();
    let submission = take_and_release(&mut runtime, &mut manager, 1)
        .unwrap()
        .unwrap();
    for now in [1, 2, 3] {
        assert!(runtime.validate_telephony_admission(&submission.admission, &manager, now));
    }
    assert!(matches!(
        runtime.submit_telephony_request(&mut manager, instance, sms(), 3),
        Err(AppError::Denied)
    ));
    assert!(runtime.validate_telephony_admission(&submission.admission, &manager, 3));
    assert!(!runtime.validate_telephony_admission(&submission.admission, &manager, 2));
    grant(
        &mut manager,
        Subject::Messages,
        &[Resource::MessagesSend],
        Mode::Deny,
        4,
    );
    assert!(!runtime.validate_telephony_admission(&submission.admission, &manager, 4));
    grant(
        &mut manager,
        Subject::Messages,
        &[Resource::MessagesSend],
        Mode::Once,
        4,
    );
    assert!(!runtime.validate_telephony_admission(&submission.admission, &manager, 4));
}

#[test]
fn continuation_checks_grant_expiry_and_global_kill_even_after_once_consumption() {
    let (mut runtime, mut manager) = fixture();
    let instance = manager.launch(AppId::Messages, 1).unwrap();
    grant(&mut manager, Subject::Messages, SMS, Mode::Once, 1);
    manager
        .trusted_policy_mut()
        .set_rule(
            Subject::Messages,
            Resource::Cellular,
            Rule::new(Mode::Once, Some(5)),
            1,
        )
        .unwrap();
    runtime
        .submit_telephony_request(&mut manager, instance, sms(), 1)
        .unwrap();
    let submission = take_and_release(&mut runtime, &mut manager, 1)
        .unwrap()
        .unwrap();
    assert!(runtime.validate_telephony_admission(&submission.admission, &manager, 4));
    assert!(!runtime.validate_telephony_admission(&submission.admission, &manager, 5));
    manager
        .trusted_policy_mut()
        .set_kill(Resource::Cellular, true, 2)
        .unwrap();
    assert!(!runtime.validate_telephony_admission(&submission.admission, &manager, 2));
    manager
        .trusted_policy_mut()
        .set_kill(Resource::Cellular, false, 3)
        .unwrap();
    assert!(!runtime.validate_telephony_admission(&submission.admission, &manager, 3));
}

#[test]
fn continuation_stops_with_instance_foreground_lock_and_data_scope() {
    let (mut runtime, mut manager) = fixture();
    let instance = manager.launch(AppId::Messages, 1).unwrap();
    grant(&mut manager, Subject::Messages, SMS, Mode::Foreground, 1);
    runtime
        .submit_telephony_request(&mut manager, instance, sms(), 1)
        .unwrap();
    let submission = take_and_release(&mut runtime, &mut manager, 1)
        .unwrap()
        .unwrap();
    manager.launch(AppId::Notes, 2).unwrap();
    assert!(!runtime.validate_telephony_admission(&submission.admission, &manager, 2));
    manager.resume(AppId::Messages, 3).unwrap();
    assert!(!runtime.validate_telephony_admission(&submission.admission, &manager, 3));
    runtime
        .submit_telephony_request(&mut manager, instance, sms(), 3)
        .unwrap();
    let submission = take_and_release(&mut runtime, &mut manager, 3)
        .unwrap()
        .unwrap();
    manager.stop(instance, false, 4).unwrap();
    assert!(!runtime.validate_telephony_admission(&submission.admission, &manager, 4));
    let instance = manager.launch(AppId::Messages, 5).unwrap();
    runtime
        .submit_telephony_request(&mut manager, instance, sms(), 5)
        .unwrap();
    let submission = take_and_release(&mut runtime, &mut manager, 5)
        .unwrap()
        .unwrap();
    runtime.begin_temporary_session(&mut manager, 6).unwrap();
    assert!(!runtime.validate_telephony_admission(&submission.admission, &manager, 6));
    assert_eq!(runtime.warm_telephony_requests(), Err(AppError::Denied));
    runtime.sign_out(&mut manager, 7).unwrap();
    runtime.warm_telephony_requests().unwrap();
    let instance = manager.launch(AppId::Messages, 7).unwrap();
    runtime
        .submit_telephony_request(&mut manager, instance, sms(), 7)
        .unwrap();
    let submission = take_and_release(&mut runtime, &mut manager, 7)
        .unwrap()
        .unwrap();
    runtime.lock(&mut manager, 8).unwrap();
    assert!(!runtime.validate_telephony_admission(&submission.admission, &manager, 8));
}

#[test]
fn caller_instance_and_every_required_permission_are_enforced() {
    let (mut runtime, mut manager) = fixture();
    let phone = manager.launch(AppId::Phone, 1).unwrap();
    assert!(matches!(
        runtime.submit_telephony_request(&mut manager, phone, dial(), 1),
        Err(AppError::Denied)
    ));
    grant(&mut manager, Subject::Phone, &CALLS[..2], Mode::Always, 1);
    assert!(matches!(
        runtime.submit_telephony_request(&mut manager, phone, dial(), 1),
        Err(AppError::Denied)
    ));
    grant(&mut manager, Subject::Phone, &CALLS[2..], Mode::Always, 1);
    let forged = AppInstanceId {
        generation: phone.generation + 1,
        ..phone
    };
    assert!(matches!(
        runtime.submit_telephony_request(&mut manager, forged, dial(), 1),
        Err(AppError::StaleInstance)
    ));
    let id = runtime
        .submit_telephony_request(&mut manager, phone, dial(), 1)
        .unwrap();
    let submitted = take_and_release(&mut runtime, &mut manager, 1)
        .unwrap()
        .unwrap();
    assert_eq!(submitted.id, id);
    assert_eq!(submitted.owner, AppId::Phone);
    assert!(matches!(&submitted.request,Request::Dial{number} if number.as_str()=="0123456789"));
    let contacts = manager.launch(AppId::Contacts, 2).unwrap();
    assert!(matches!(
        runtime.submit_telephony_request(&mut manager, contacts, dial(), 2),
        Err(AppError::Denied)
    ));
    let messages = manager.launch(AppId::Messages, 3).unwrap();
    grant(&mut manager, Subject::Messages, SMS, Mode::Always, 3);
    assert!(
        runtime
            .submit_telephony_request(
                &mut manager,
                messages,
                Request::Sms {
                    number: Text::literal("123"),
                    text: Text::literal("bonjour")
                },
                3
            )
            .is_ok()
    );
    assert!(matches!(
        runtime.submit_telephony_request(&mut manager, messages, dial(), 3),
        Err(AppError::Denied)
    ));
    assert_eq!(
        take_and_release(&mut runtime, &mut manager, 3)
            .unwrap()
            .unwrap()
            .owner,
        AppId::Messages
    );
}

#[test]
fn bounded_fifo_checks_revocation_again_and_never_reuses_request_ids() {
    let (mut runtime, mut manager) = fixture();
    let phone = manager.launch(AppId::Phone, 1).unwrap();
    grant(&mut manager, Subject::Phone, CALLS, Mode::Always, 1);
    let mut ids = Vec::new();
    for i in 0..gen_runtime::telephony::CAPACITY {
        ids.push(
            runtime
                .submit_telephony_request(
                    &mut manager,
                    phone,
                    Request::Dial {
                        number: Text::new(&format!("01234{i}")).unwrap(),
                    },
                    1,
                )
                .unwrap(),
        );
    }
    assert!(matches!(
        runtime.submit_telephony_request(&mut manager, phone, dial(), 1),
        Err(AppError::Busy)
    ));
    for id in ids {
        assert_eq!(
            take_and_release(&mut runtime, &mut manager, 1)
                .unwrap()
                .unwrap()
                .id,
            id
        );
    }
    assert!(!runtime.telephony_pending());
    let previous = runtime
        .submit_telephony_request(&mut manager, phone, dial(), 2)
        .unwrap();
    grant(
        &mut manager,
        Subject::Phone,
        &[Resource::Calls],
        Mode::Deny,
        2,
    );
    grant(
        &mut manager,
        Subject::Phone,
        &[Resource::Calls],
        Mode::Always,
        2,
    );
    assert!(
        take_and_release(&mut runtime, &mut manager, 2)
            .unwrap()
            .is_none()
    );
    let next = runtime
        .submit_telephony_request(&mut manager, phone, dial(), 2)
        .unwrap();
    assert!(next > previous);
    manager.stop(phone, false, 2).unwrap();
    assert!(
        take_and_release(&mut runtime, &mut manager, 2)
            .unwrap()
            .is_none()
    );
}

#[test]
fn one_shot_is_consumed_only_at_dispatch_and_lock_or_scope_switch_erases_queue() {
    let (mut runtime, mut manager) = fixture();
    let phone = manager.launch(AppId::Phone, 1).unwrap();
    grant(&mut manager, Subject::Phone, CALLS, Mode::Once, 1);
    runtime
        .submit_telephony_request(
            &mut manager,
            phone,
            Request::Dial {
                number: Text::literal("98765"),
            },
            1,
        )
        .unwrap();
    runtime
        .submit_telephony_request(&mut manager, phone, dial(), 1)
        .unwrap();
    assert!(
        take_and_release(&mut runtime, &mut manager, 1)
            .unwrap()
            .is_some()
    );
    assert!(
        take_and_release(&mut runtime, &mut manager, 1)
            .unwrap()
            .is_none()
    );
    grant(&mut manager, Subject::Phone, CALLS, Mode::Always, 2);
    runtime
        .submit_telephony_request(&mut manager, phone, dial(), 2)
        .unwrap();
    runtime.lock(&mut manager, 2).unwrap();
    assert!(!runtime.telephony_pending());
    assert!(matches!(
        take_and_release(&mut runtime, &mut manager, 2),
        Err(AppError::Locked)
    ));
    runtime
        .unlock(&mut manager, &mut b"test password".to_vec(), 3)
        .unwrap();
    runtime.warm_telephony_requests().unwrap();
    let phone = manager.launch(AppId::Phone, 3).unwrap();
    grant(&mut manager, Subject::Phone, CALLS, Mode::Always, 3);
    runtime
        .submit_telephony_request(&mut manager, phone, dial(), 3)
        .unwrap();
    runtime.begin_temporary_session(&mut manager, 3).unwrap();
    assert!(!runtime.telephony_pending());
    assert!(
        take_and_release(&mut runtime, &mut manager, 3)
            .unwrap()
            .is_none()
    );
}

#[test]
fn queued_foreground_request_cannot_outlive_foreground_or_clock_validity() {
    let (mut runtime, mut manager) = fixture();
    let phone = manager.launch(AppId::Phone, 1).unwrap();
    grant(&mut manager, Subject::Phone, CALLS, Mode::Foreground, 1);
    runtime
        .submit_telephony_request(&mut manager, phone, dial(), 1)
        .unwrap();
    manager.launch(AppId::Notes, 2).unwrap();
    assert!(
        take_and_release(&mut runtime, &mut manager, 2)
            .unwrap()
            .is_none()
    );
    let phone = manager.resume(AppId::Phone, 3).unwrap();
    runtime
        .submit_telephony_request(&mut manager, phone, dial(), 3)
        .unwrap();
    assert!(matches!(
        take_and_release(&mut runtime, &mut manager, 2),
        Err(AppError::Locked)
    ));
    assert!(!runtime.telephony_pending());
}

#[test]
fn handoff_guard_closes_take_to_commit_gap_and_is_bounded_until_explicit_release() {
    let (mut runtime, mut manager) = fixture();
    let phone = manager.launch(AppId::Phone, 1).unwrap();
    grant(&mut manager, Subject::Phone, CALLS, Mode::Always, 1);
    let mut ids = Vec::new();
    for i in 0..gen_runtime::telephony::CAPACITY {
        let number = Text::new(&format!("123{i}")).unwrap();
        runtime
            .submit_telephony_request(&mut manager, phone, Request::Dial { number }, 1)
            .unwrap();
        let submission = runtime
            .take_telephony_request(&mut manager, 1)
            .unwrap()
            .unwrap();
        assert_eq!(
            runtime.telephony_pending_request(&manager, phone, &Request::Dial { number }, 1),
            Ok(true)
        );
        assert_eq!(
            runtime.submit_telephony_request(&mut manager, phone, Request::Dial { number }, 1),
            Err(AppError::Busy)
        );
        ids.push(submission.id);
    }
    runtime
        .submit_telephony_request(&mut manager, phone, dial(), 1)
        .unwrap();
    assert!(matches!(
        runtime.take_telephony_request(&mut manager, 1),
        Err(AppError::Busy)
    ));
    runtime.release_telephony_handoff(ids[0]);
    assert_eq!(
        runtime.telephony_pending_request(
            &manager,
            phone,
            &Request::Dial {
                number: Text::literal("1230")
            },
            1
        ),
        Ok(false)
    );
    assert!(
        runtime
            .take_telephony_request(&mut manager, 1)
            .unwrap()
            .is_some()
    );
    runtime.lock(&mut manager, 2).unwrap();
    assert_eq!(
        runtime.telephony_pending_request(&manager, phone, &dial(), 2),
        Err(AppError::Locked)
    );
}

#[test]
fn distinct_intentions_can_have_identical_content_and_a_token_is_admitted_once() {
    let (mut runtime, mut manager) = fixture();
    let instance = manager.launch(AppId::Messages, 1).unwrap();
    grant(&mut manager, Subject::Messages, SMS, Mode::Always, 1);
    runtime.prepare_telephony_intents(AppId::Messages).unwrap();
    let first = runtime
        .next_telephony_intent(&manager, instance, 1)
        .unwrap();
    let second = runtime
        .next_telephony_intent(&manager, instance, 1)
        .unwrap();
    assert_ne!(first, second);
    let id = runtime
        .submit_telephony_intent(&mut manager, instance, first, sms(), 1)
        .unwrap();
    assert_eq!(
        runtime
            .submit_telephony_intent(&mut manager, instance, first, sms(), 1)
            .unwrap(),
        id
    );
    let id2 = runtime
        .submit_telephony_intent(&mut manager, instance, second, sms(), 1)
        .unwrap();
    assert_ne!(id, id2);
    assert_eq!(
        runtime.cancel_telephony_intent(&manager, instance, first, 1),
        Err(AppError::Busy)
    );
    let one = runtime
        .take_telephony_request(&mut manager, 1)
        .unwrap()
        .unwrap();
    assert_eq!(one.intent, Some(first));
    assert_eq!(
        runtime
            .submit_telephony_intent(&mut manager, instance, first, sms(), 1)
            .unwrap(),
        id
    );
    let two = runtime
        .take_telephony_request(&mut manager, 1)
        .unwrap()
        .unwrap();
    assert_eq!(two.intent, Some(second));
    assert!(
        runtime
            .take_telephony_request(&mut manager, 1)
            .unwrap()
            .is_none()
    );
    let unminted = gen_app_contract::telephony_request::IntentId::from_bytes([99; 16]).unwrap();
    assert_eq!(
        runtime.submit_telephony_intent(&mut manager, instance, unminted, sms(), 1),
        Err(AppError::StaleInstance)
    );
}

#[test]
fn unused_intention_expires_on_lock_and_explicit_abandon_releases_its_slot() {
    let (mut runtime, mut manager) = fixture();
    let instance = manager.launch(AppId::Messages, 1).unwrap();
    runtime.prepare_telephony_intents(AppId::Messages).unwrap();
    let canceled = runtime
        .next_telephony_intent(&manager, instance, 1)
        .unwrap();
    assert!(matches!(
        runtime.telephony_intent_status(&manager, instance, canceled, 1),
        Ok(None)
    ));
    runtime
        .cancel_telephony_intent(&manager, instance, canceled, 1)
        .unwrap();
    assert!(matches!(
        runtime.telephony_intent_status(&manager, instance, canceled, 1),
        Err(AppError::StaleInstance)
    ));
    for _ in 0..80 {
        runtime.prepare_telephony_intents(AppId::Messages).unwrap();
        let id = runtime
            .next_telephony_intent(&manager, instance, 1)
            .unwrap();
        runtime
            .cancel_telephony_intent(&manager, instance, id, 1)
            .unwrap();
    }
    let expired = runtime
        .next_telephony_intent(&manager, instance, 1)
        .unwrap();
    runtime.lock(&mut manager, 2).unwrap();
    runtime
        .unlock(&mut manager, &mut b"test password".to_vec(), 3)
        .unwrap();
    let instance = manager.launch(AppId::Messages, 3).unwrap();
    runtime.prepare_telephony_intents(AppId::Messages).unwrap();
    assert!(matches!(
        runtime.telephony_intent_status(&manager, instance, expired, 3),
        Err(AppError::StaleInstance)
    ));
}

#[test]
fn reused_intention_never_silently_accepts_a_changed_payload_in_queue_or_handoff() {
    let (mut runtime, mut manager) = fixture();
    let instance = manager.launch(AppId::Messages, 1).unwrap();
    grant(&mut manager, Subject::Messages, SMS, Mode::Always, 1);
    runtime.prepare_telephony_intents(AppId::Messages).unwrap();
    let intent = runtime
        .next_telephony_intent(&manager, instance, 1)
        .unwrap();
    let id = runtime
        .submit_telephony_intent(&mut manager, instance, intent, sms(), 1)
        .unwrap();
    for transferred in [false, true] {
        if transferred {
            assert_eq!(
                runtime
                    .take_telephony_request(&mut manager, 1)
                    .unwrap()
                    .unwrap()
                    .id,
                id
            );
        }
        for changed in [
            Request::Sms {
                number: Text::literal("12345"),
                text: Text::literal("modified"),
            },
            Request::Sms {
                number: Text::literal("987"),
                text: Text::literal("private message"),
            },
            Request::Dial {
                number: Text::literal("12345"),
            },
        ] {
            assert_eq!(
                runtime.submit_telephony_intent(&mut manager, instance, intent, changed, 1),
                Err(AppError::Invalid)
            );
        }
        assert_eq!(
            runtime.submit_telephony_intent(&mut manager, instance, intent, sms(), 1),
            Ok(id)
        );
    }
    assert!(
        runtime
            .take_telephony_request(&mut manager, 1)
            .unwrap()
            .is_none()
    );
}

#[test]
fn durable_intention_is_reconciled_by_status_without_reaccepting_any_payload() {
    use gen_app_contract::telephony_request::IntentPhase;
    use gen_runtime::communication_store::OutgoingContext;
    let (mut runtime, mut manager) = fixture();
    let instance = manager.launch(AppId::Messages, 1).unwrap();
    grant(&mut manager, Subject::Messages, SMS, Mode::Always, 1);
    runtime.prepare_telephony_intents(AppId::Messages).unwrap();
    let intent = runtime
        .next_telephony_intent(&manager, instance, 1)
        .unwrap();
    runtime
        .submit_telephony_intent(&mut manager, instance, intent, sms(), 1)
        .unwrap();
    let submission = runtime
        .take_telephony_request(&mut manager, 1)
        .unwrap()
        .unwrap();
    let saved = runtime
        .save_outgoing_intent_identified(
            submission.owner,
            intent,
            &submission.request,
            OutgoingContext {
                subscription: 1,
                stable_sim: [2; 32],
                modem_identity: [3; 32],
                at: 1,
            },
        )
        .unwrap();
    let assert_status = |runtime: &mut Runtime<Disk>,
                         manager: &mut ApplicationManager,
                         instance: AppInstanceId,
                         now: u64| {
        for request in [
            sms(),
            Request::Sms {
                number: Text::literal("999"),
                text: Text::literal("changed after commit"),
            },
        ] {
            assert_eq!(
                runtime.submit_telephony_intent(manager, instance, intent, request, now),
                Err(AppError::Busy)
            );
        }
        let status = runtime
            .telephony_intent_status(manager, instance, intent, now)
            .unwrap()
            .unwrap();
        assert_eq!(status.journal, Some(saved.id.to_bytes()));
        assert!(!runtime.telephony_pending());
        assert!(
            runtime
                .take_telephony_request(manager, now)
                .unwrap()
                .is_none()
        );
        let row = runtime.read_communication_record(saved.id).unwrap();
        let Request::Sms { number, text } = sms() else {
            panic!()
        };
        assert_eq!(row.number, number);
        assert_eq!(row.text.as_str(), text.as_str());
        status.phase
    };
    assert_eq!(
        assert_status(&mut runtime, &mut manager, instance, 1),
        IntentPhase::Intent
    );
    let mut runtime = Runtime::mount(runtime.into_device()).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .unlock(&mut manager, &mut b"test password".to_vec(), 0)
        .unwrap();
    runtime.warm_telephony_requests().unwrap();
    let instance = manager.launch(AppId::Messages, 1).unwrap();
    assert_eq!(
        assert_status(&mut runtime, &mut manager, instance, 1),
        IntentPhase::Unknown
    );
}

#[test]
fn collection_intention_misses_are_bounded_scope_bound_and_resolved_outside_syscalls() {
    use gen_app_contract::telephony_request::{IntentId, IntentPhase};
    use gen_runtime::communication_store::{OutgoingContext, State};
    let disk = gen_storage::ObjectStore::format_v2(Disk(vec![[0; SECTOR_SIZE]; 32768]))
        .unwrap()
        .into_device();
    let mut runtime = Runtime::mount(disk).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .provision(&mut manager, &mut b"test password".to_vec(), 0)
        .unwrap();
    let intent = IntentId::from_bytes([31; 16]).unwrap();
    let saved = runtime
        .save_outgoing_intent_identified(
            AppId::Messages,
            intent,
            &sms(),
            OutgoingContext {
                subscription: 1,
                stable_sim: [2; 32],
                modem_identity: [3; 32],
                at: 1,
            },
        )
        .unwrap();
    runtime
        .update_communication_status(saved.id, State::Failed)
        .unwrap();
    runtime.ack_communication_notification(saved.id).unwrap();
    runtime.purge_communication_record(saved.id).unwrap();
    let mut runtime = Runtime::mount(runtime.into_device()).unwrap();
    runtime
        .unlock(&mut manager, &mut b"test password".to_vec(), 1)
        .unwrap();
    let instance = manager.launch(AppId::Messages, 1).unwrap();
    runtime.prepare_telephony_intents(AppId::Messages).unwrap();
    assert!(matches!(
        runtime.telephony_intent_status(&manager, instance, intent, 1),
        Err(AppError::Busy)
    ));
    assert!(runtime.telephony_pending());
    assert!(runtime.service_telephony_intent_queries().unwrap());
    let status = runtime
        .telephony_intent_status(&manager, instance, intent, 1)
        .unwrap()
        .unwrap();
    assert_eq!(status.phase, IntentPhase::Failed);
    assert_eq!(status.journal, Some(saved.id.to_bytes()));
    assert!(!runtime.telephony_pending());
    // A different authenticated owner learns no foreign intent status.
    let calls = manager.launch(AppId::Phone, 1).unwrap();
    assert!(matches!(
        runtime.telephony_intent_status(&manager, calls, intent, 1),
        Err(AppError::Busy)
    ));
    assert!(runtime.service_telephony_intent_queries().unwrap());
    assert!(matches!(
        runtime.telephony_intent_status(&manager, calls, intent, 1),
        Err(AppError::StaleInstance)
    ));
    // At most eight cold misses are retained. An absent entry never becomes a
    // newly issued token; negative facts are scope/epoch bound and erased on lock.
    let instance = manager.launch(AppId::Messages, 1).unwrap();
    for i in 40..49 {
        let unknown = IntentId::from_bytes([i; 16]).unwrap();
        assert!(matches!(
            runtime.telephony_intent_status(&manager, instance, unknown, 1),
            Err(AppError::Busy)
        ));
    }
    for _ in 0..8 {
        assert!(runtime.service_telephony_intent_queries().unwrap());
    }
    assert!(!runtime.service_telephony_intent_queries().unwrap());
    let unknown = IntentId::from_bytes([40; 16]).unwrap();
    assert!(matches!(
        runtime.telephony_intent_status(&manager, instance, unknown, 1),
        Err(AppError::StaleInstance)
    ));
    let missing = IntentId::from_bytes([60; 16]).unwrap();
    assert!(matches!(
        runtime.telephony_intent_status(&manager, instance, missing, 1),
        Err(AppError::Busy)
    ));
    runtime.lock(&mut manager, 2).unwrap();
    assert!(!runtime.telephony_pending());
    assert!(!runtime.service_telephony_intent_queries().unwrap());
}
