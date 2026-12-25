use gen_app_contract::{
    AppError, AppId, Mode, Resource, Rule, Subject, Text, telephony_request::Request,
};
use gen_apps::ApplicationManager;
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::{
    Runtime,
    communication_store::{CallEvent, IncomingSms, PAGE_RECORDS, State},
};
use gen_system::account::{AccountId, VerifiedAccount};
use std::{cell::Cell, rc::Rc};

#[derive(Clone)]
struct Disk {
    sectors: Vec<[u8; SECTOR_SIZE]>,
    remaining: Rc<Cell<Option<usize>>>,
    reads: Rc<Cell<usize>>,
}
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.sectors.len() as u64
    }
    fn read_sector(&mut self, n: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        self.reads.set(self.reads.get() + 1);
        *out = *self.sectors.get(n as usize).ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, n: u64, bytes: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        if let Some(left) = self.remaining.get() {
            if left == 0 {
                return Err(DeviceError::Failed);
            }
            self.remaining.set(Some(left - 1));
        }
        *self
            .sectors
            .get_mut(n as usize)
            .ok_or(DeviceError::Bounds)? = *bytes;
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        if self.remaining.get() == Some(0) {
            Err(DeviceError::Failed)
        } else {
            Ok(())
        }
    }
}
fn fixture() -> (Runtime<Disk>, ApplicationManager) {
    let mut runtime = Runtime::format(Disk {
        sectors: vec![[0; SECTOR_SIZE]; 8192],
        remaining: Rc::new(Cell::new(None)),
        reads: Rc::new(Cell::new(0)),
    })
    .unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .provision(&mut manager, &mut b"journal test password".to_vec(), 0)
        .unwrap();
    (runtime, manager)
}
fn mount(disk: Disk) -> (Runtime<Disk>, ApplicationManager) {
    let mut runtime = Runtime::mount(disk).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .unlock(&mut manager, &mut b"journal test password".to_vec(), 0)
        .unwrap();
    (runtime, manager)
}
fn outgoing() -> Request {
    Request::Sms {
        number: Text::literal("+33123456789"),
        text: Text::literal("private outgoing text"),
    }
}
#[test]
fn incoming_call_ids_are_durable_allocations_with_authenticated_sim_metadata() {
    use gen_runtime::communication_store::{Kind, OutgoingContext};
    let context = || OutgoingContext {
        subscription: 9,
        stable_sim: [3; 32],
        modem_identity: [4; 32],
        at: 42,
    };
    let (mut runtime, _) = fixture();
    let id = runtime
        .save_incoming_call(context(), State::Ringing)
        .unwrap();
    let record = runtime.read_communication_record(id).unwrap();
    assert_eq!(record.kind, Kind::IncomingCall);
    assert_eq!(record.state, State::Unknown); // History never asserts a live radio state.
    assert_eq!((record.subscription, record.at), (9, 42));
    assert_eq!(
        (record.stable_sim, record.modem_identity),
        ([3; 32], [4; 32])
    );
    assert!(record.number.is_empty());
    runtime
        .update_communication_status(id, State::Active)
        .unwrap();
    assert_eq!(
        runtime.update_communication_status(id, State::Ringing),
        Err(AppError::Invalid)
    );
    runtime
        .update_communication_status(id, State::Ended)
        .unwrap();
    let (mut runtime, mut manager) = mount(runtime.into_device());
    let second = runtime
        .save_incoming_call(context(), State::Missed)
        .unwrap();
    assert_ne!(id, second);
    assert!(second.value() > id.value());
    assert_eq!(
        runtime.read_communication_record(id).unwrap().state,
        State::Ended
    );
    let mut invalid = context();
    invalid.stable_sim = [0; 32];
    assert_eq!(
        runtime.save_incoming_call(invalid, State::Missed),
        Err(AppError::Invalid)
    );
    assert_eq!(
        runtime.save_incoming_call(context(), State::Received),
        Err(AppError::Invalid)
    );
    runtime.lock(&mut manager, 1).unwrap();
    assert_eq!(
        runtime.save_incoming_call(context(), State::Missed),
        Err(AppError::Locked)
    );
}
fn incoming<'a>(sim: u8, tpdu: &'a [u8]) -> IncomingSms<'a> {
    IncomingSms {
        subscription: 1,
        stable_sim: [sim; 32],
        modem_identity: [7; 32],
        tpdu,
        origin: "+33123456789",
        text: "private received\nsecond line",
        at: 42,
    }
}

#[test]
fn durable_intent_and_outcomes_are_encrypted_and_never_replayed_after_remount() {
    let (mut runtime, _) = fixture();
    let id = runtime
        .save_outgoing_intent(AppId::Messages, &outgoing())
        .unwrap();
    runtime
        .update_communication_status(id, State::InFlight)
        .unwrap();
    let disk = runtime.into_device();
    let raw = disk.sectors.iter().flatten().copied().collect::<Vec<_>>();
    for secret in [&b"+33123456789"[..], &b"private outgoing text"[..]] {
        assert!(!raw.windows(secret.len()).any(|b| b == secret));
    }
    let (mut runtime, _) = mount(disk);
    let page = runtime.read_communication_page(None).unwrap();
    assert_eq!(page.records.len(), 1);
    assert_eq!(page.records[0].id, id);
    assert_eq!(page.records[0].state, State::Unknown);
    assert_eq!(page.records[0].text.as_str(), "private outgoing text");
    assert!(!runtime.telephony_pending());
    runtime
        .update_communication_status(id, State::Submitted)
        .unwrap();
    runtime
        .update_communication_status(id, State::Delivered)
        .unwrap();
    assert_eq!(
        runtime.update_communication_status(id, State::InFlight),
        Err(AppError::Invalid)
    );
    let (mut runtime, _) = mount(runtime.into_device());
    assert_eq!(
        runtime.read_communication_page(None).unwrap().records[0].state,
        State::Delivered
    );
}

#[test]
fn received_fragments_deduplicate_by_sim_and_tpdu_across_reboots_and_call_events_update() {
    let (mut runtime, _) = fixture();
    let id = runtime
        .save_received_sms(incoming(1, b"original TPDU"))
        .unwrap();
    let mut repeated = incoming(1, b"original TPDU");
    repeated.modem_identity = [9; 32];
    repeated.at = 99;
    assert_eq!(runtime.save_received_sms(repeated).unwrap(), id);
    let (mut runtime, _) = mount(runtime.into_device());
    assert_eq!(
        runtime
            .save_received_sms(incoming(1, b"original TPDU"))
            .unwrap(),
        id
    );
    let other = runtime
        .save_received_sms(incoming(2, b"original TPDU"))
        .unwrap();
    assert_ne!(other, id);
    let call = runtime
        .save_call_event(CallEvent {
            subscription: 1,
            event_identity: [3; 32],
            number: "123",
            state: State::Ringing,
            at: 51,
        })
        .unwrap();
    assert_eq!(
        runtime
            .save_call_event(CallEvent {
                subscription: 1,
                event_identity: [3; 32],
                number: "123",
                state: State::Ended,
                at: 59
            })
            .unwrap(),
        call
    );
    let records = runtime.read_communication_page(None).unwrap().records;
    assert_eq!(records.len(), 3);
    assert_eq!(records[0].state, State::Ended);
    assert_eq!(records[1].text.as_str(), "private received\nsecond line");
}

#[test]
fn scopes_and_lock_fence_journal_ids_and_temporary_reception_never_claims_durability() {
    let (mut runtime, mut manager) = fixture();
    let id = runtime
        .save_outgoing_intent(AppId::Messages, &outgoing())
        .unwrap();
    runtime
        .bind_account(
            &mut manager,
            VerifiedAccount {
                id: AccountId([2; 32]),
            },
            1,
        )
        .unwrap();
    assert!(
        runtime
            .read_communication_page(None)
            .unwrap()
            .records
            .is_empty()
    );
    assert_eq!(
        runtime.update_communication_status(id, State::Failed),
        Err(AppError::StaleInstance)
    );
    runtime.sign_out(&mut manager, 2).unwrap();
    assert_eq!(
        runtime.read_communication_page(None).unwrap().records[0].id,
        id
    );
    runtime.begin_temporary_session(&mut manager, 3).unwrap();
    assert_eq!(
        runtime.save_received_sms(incoming(1, b"pending modem SMS")),
        Err(AppError::Denied)
    );
    assert!(matches!(
        runtime.read_communication_page(None),
        Err(AppError::Denied)
    ));
    runtime.lock(&mut manager, 4).unwrap();
    assert_eq!(
        runtime.save_received_sms(incoming(1, b"pending modem SMS")),
        Err(AppError::Locked)
    );
}

#[test]
fn pagination_uses_page_objects_and_rejects_cursors_after_updates() {
    let (runtime, _) = fixture();
    let baseline = runtime.into_device();
    let baseline_objects = gen_storage::ObjectStore::mount(baseline.clone())
        .unwrap()
        .keys()
        .count();
    let (mut runtime, _) = mount(baseline);
    let mut first = None;
    for _ in 0..PAGE_RECORDS + 1 {
        let id = runtime
            .save_outgoing_intent(AppId::Messages, &outgoing())
            .unwrap();
        first.get_or_insert(id);
    }
    let page = runtime.read_communication_page(None).unwrap();
    assert_eq!(page.records.len(), 1);
    let cursor = page.next.unwrap();
    let older = runtime.read_communication_page(Some(cursor)).unwrap();
    assert_eq!(older.records.len(), PAGE_RECORDS);
    assert!(older.next.is_none());
    assert_eq!(older.records.last().unwrap().id, first.unwrap());
    runtime
        .update_communication_status(first.unwrap(), State::Failed)
        .unwrap();
    assert!(matches!(
        runtime.read_communication_page(Some(cursor)),
        Err(AppError::StaleInstance)
    ));
    let mut store = gen_storage::ObjectStore::mount(runtime.into_device()).unwrap();
    assert_eq!(
        store.keys().count(),
        baseline_objects + 3,
        "one index and two pages, not one object per record"
    );
    // A missing index with retained pages is corrupt state, not a fresh journal.
    let keys = store.keys().collect::<Vec<_>>();
    let newest = store.generation();
    let index = keys
        .into_iter()
        .filter_map(|id| {
            let record = store.read(id).ok()?;
            (record.revision == newest).then_some((record.bytes.len(), id))
        })
        .max_by_key(|(len, _)| *len)
        .unwrap()
        .1;
    let mut tx = store.begin(0).unwrap();
    tx.remove(index);
    tx.commit().unwrap();
    let (mut runtime, _) = mount(store.into_device());
    assert!(matches!(
        runtime.read_communication_page(None),
        Err(AppError::Storage)
    ));
}

#[test]
fn power_loss_between_page_and_index_never_acknowledges_a_partial_received_record() {
    let (mut runtime, _) = fixture();
    runtime
        .save_outgoing_intent(AppId::Messages, &outgoing())
        .unwrap();
    let baseline = runtime.into_device();
    for cut in [0, 1, 20, 32, 90, 150, 180] {
        let disk = baseline.clone();
        let fail = disk.remaining.clone();
        fail.set(None);
        let (mut runtime, _) = mount(disk);
        fail.set(Some(cut));
        let result = runtime.save_received_sms(incoming(1, b"durable-before-ack"));
        if result.is_err() {
            assert!(!runtime.unlocked());
        }
        let disk = runtime.into_device();
        fail.set(None);
        let (mut runtime, _) = mount(disk);
        let before = runtime.read_communication_page(None).unwrap().records.len();
        assert!(before == 1 || before == 2, "cut {cut}");
        if result.is_ok() {
            assert_eq!(before, 2, "successful return must be durable");
        }
        let retry = runtime
            .save_received_sms(incoming(1, b"durable-before-ack"))
            .unwrap();
        if let Ok(committed) = result {
            assert_eq!(retry, committed);
        }
        assert_eq!(
            runtime.read_communication_page(None).unwrap().records.len(),
            2
        );
    }
}

#[test]
fn authenticated_pending_cache_fences_duplicates_without_io_and_survives_remount() {
    let (runtime, _) = fixture();
    let disk = runtime.into_device();
    let reads = disk.reads.clone();
    let (mut runtime, mut manager) = mount(disk);
    let instance = manager.launch(AppId::Messages, 1).unwrap();
    for resource in [Resource::MessagesSend, Resource::Cellular] {
        manager
            .trusted_policy_mut()
            .set_rule(
                Subject::Messages,
                resource,
                Rule::new(Mode::Always, None),
                1,
            )
            .unwrap();
    }
    assert_eq!(
        runtime.telephony_pending_request(&manager, instance, &outgoing(), 1),
        Err(AppError::Busy)
    );
    runtime.warm_telephony_requests().unwrap();
    let before = reads.get();
    assert_eq!(
        runtime.telephony_pending_request(&manager, instance, &outgoing(), 1),
        Ok(false)
    );
    runtime
        .submit_telephony_request(&mut manager, instance, outgoing(), 1)
        .unwrap();
    assert_eq!(
        runtime.telephony_pending_request(&manager, instance, &outgoing(), 1),
        Ok(true)
    );
    assert_eq!(
        runtime.submit_telephony_request(&mut manager, instance, outgoing(), 1),
        Err(AppError::Busy)
    );
    assert_eq!(
        reads.get(),
        before,
        "ABI query and admission must not perform storage I/O"
    );
    let request = runtime
        .take_telephony_request(&mut manager, 1)
        .unwrap()
        .unwrap();
    assert_eq!(
        runtime.telephony_pending_request(&manager, instance, &outgoing(), 1),
        Ok(true)
    );
    assert_eq!(
        runtime.submit_telephony_request(&mut manager, instance, outgoing(), 1),
        Err(AppError::Busy)
    );
    let id = runtime
        .save_outgoing_intent_for(
            request.owner,
            &request.request,
            gen_runtime::communication_store::OutgoingContext {
                subscription: 7,
                stable_sim: [8; 32],
                modem_identity: [9; 32],
                at: 50,
            },
        )
        .unwrap();
    let saved = runtime.read_communication_record(id).unwrap();
    assert_eq!(saved.owner, AppId::Messages);
    assert_eq!(
        (
            saved.subscription,
            saved.at,
            saved.stable_sim,
            saved.modem_identity
        ),
        (7, 50, [8; 32], [9; 32])
    );
    assert_eq!(
        gen_runtime::communication_store::JournalId::from_bytes(&id.to_bytes()),
        Ok(id)
    );
    assert!(gen_runtime::communication_store::JournalId::from_bytes(&id.to_bytes()[..39]).is_err());
    runtime
        .update_communication_status(id, State::InFlight)
        .unwrap();
    runtime
        .update_communication_status(id, State::Submitted)
        .unwrap();
    let (mut runtime, mut manager) = mount(runtime.into_device());
    let instance = manager.launch(AppId::Messages, 1).unwrap();
    runtime.warm_telephony_requests().unwrap();
    assert_eq!(
        runtime.telephony_pending_request(&manager, instance, &outgoing(), 1),
        Ok(true)
    );
    let other = manager.launch(AppId::Contacts, 1).unwrap();
    assert_eq!(
        runtime.telephony_pending_request(&manager, other, &outgoing(), 1),
        Ok(false)
    );
    manager.stop(other, false, 1).unwrap();
    assert_eq!(
        runtime.telephony_pending_request(&manager, other, &outgoing(), 1),
        Err(AppError::StaleInstance)
    );
    runtime
        .update_communication_status(id, State::Failed)
        .unwrap();
    assert_eq!(
        runtime.telephony_pending_request(&manager, instance, &outgoing(), 1),
        Ok(false)
    );
    runtime.lock(&mut manager, 2).unwrap();
    assert_eq!(
        runtime.telephony_pending_request(&manager, instance, &outgoing(), 2),
        Err(AppError::Locked)
    );
}

#[test]
fn intent_identity_and_notification_outbox_survive_restart_without_content_dedup() {
    use gen_app_contract::telephony_request::IntentId;
    use gen_runtime::communication_store::OutgoingContext;
    let (mut runtime, _) = fixture();
    let context = || OutgoingContext {
        subscription: 1,
        stable_sim: [3; 32],
        modem_identity: [4; 32],
        at: 10,
    };
    let first = IntentId::from_bytes([1; 16]).unwrap();
    let second = IntentId::from_bytes([2; 16]).unwrap();
    let one = runtime
        .save_outgoing_intent_identified(AppId::Messages, first, &outgoing(), context())
        .unwrap();
    assert!(one.created);
    let retry = runtime
        .save_outgoing_intent_identified(AppId::Messages, first, &outgoing(), context())
        .unwrap();
    assert!(!retry.created);
    assert_eq!(retry.id, one.id);
    let two = runtime
        .save_outgoing_intent_identified(AppId::Messages, second, &outgoing(), context())
        .unwrap();
    assert!(two.created);
    assert_ne!(two.id, one.id);
    runtime
        .update_communication_status(one.id, State::Failed)
        .unwrap();
    let (mut runtime, _) = mount(runtime.into_device());
    assert_eq!(
        runtime.pending_communication_notification().unwrap(),
        Some(one.id)
    );
    assert!(
        !runtime
            .save_outgoing_intent_identified(AppId::Messages, first, &outgoing(), context())
            .unwrap()
            .created
    );
    runtime.ack_communication_notification(one.id).unwrap();
    let (mut runtime, _) = mount(runtime.into_device());
    assert_eq!(runtime.pending_communication_notification().unwrap(), None);
    assert_eq!(
        runtime.read_communication_page(None).unwrap().records.len(),
        2
    );
}

#[test]
fn locked_receipts_require_first_unlock_capability_and_import_once_after_restart() {
    let (mut runtime, mut manager) = fixture();
    runtime.prepare_sealed_reception().unwrap();
    runtime.lock(&mut manager, 1).unwrap();
    runtime
        .save_sealed_received_sms(incoming(4, b"locked receipt"))
        .unwrap();
    assert!(runtime.import_sealed_receipt().is_err());
    let disk = runtime.into_device();
    assert!(
        !disk
            .sectors
            .iter()
            .flatten()
            .copied()
            .collect::<Vec<_>>()
            .windows(b"private received".len())
            .any(|b| b == b"private received")
    );
    let mut runtime = Runtime::mount(disk).unwrap();
    let mut manager = ApplicationManager::new();
    assert!(
        runtime
            .save_sealed_received_sms(incoming(4, b"before unlock"))
            .is_err()
    );
    runtime
        .unlock(&mut manager, &mut b"journal test password".to_vec(), 0)
        .unwrap();
    runtime.prepare_sealed_reception().unwrap();
    let id = runtime.import_sealed_receipt().unwrap().unwrap();
    assert_eq!(
        runtime.pending_communication_notification().unwrap(),
        Some(id)
    );
    assert_eq!(runtime.import_sealed_receipt().unwrap(), None);
    runtime.lock(&mut manager, 1).unwrap();
    runtime
        .save_sealed_received_sms(incoming(4, b"locked receipt"))
        .unwrap();
    runtime
        .unlock(&mut manager, &mut b"journal test password".to_vec(), 2)
        .unwrap();
    runtime.prepare_sealed_reception().unwrap();
    assert_eq!(runtime.import_sealed_receipt().unwrap(), Some(id));
    assert_eq!(
        runtime.read_communication_page(None).unwrap().records.len(),
        1
    );
    runtime.revoke_sealed_reception();
    assert!(
        runtime
            .save_sealed_received_sms(incoming(4, b"revoked"))
            .is_err()
    );
}

#[test]
fn private_blobs_stage_atomically_authenticate_ranges_and_recover_without_publishing() {
    use gen_telephony::{
        Error,
        private_io::{Blob, Store},
    };
    use sha2::{Digest, Sha256};
    let (mut runtime, mut manager) = fixture();
    let body = (0..10000).map(|n| (n % 251) as u8).collect::<Vec<_>>();
    let hash: [u8; 32] = Sha256::digest(&body).into();
    let mut store = runtime.private_blob_store();
    assert_eq!(store.reserve(300 * 1024 + 1), Err(Error::Exhausted));
    let id = store.reserve(20000).unwrap();
    store.append(id, 0, &body[..4096]).unwrap();
    store.append(id, 0, &body[..4096]).unwrap();
    assert!(store.append(id, 1, b"wrong").is_err());
    assert!(
        store
            .read(
                &Blob {
                    id,
                    length: 4096,
                    sha256: hash
                },
                0,
                &mut [0; 4]
            )
            .is_err()
    );
    store.append(id, 4096, &body[4096..7000]).unwrap();
    store.append(id, 7000, &body[7000..]).unwrap(); // spans an 8 KiB segment boundary
    assert!(store.seal(id, 10000, [0; 32]).is_err());
    let blob = store.seal(id, 10000, hash).unwrap();
    let mut bytes = [0; 4096];
    assert_eq!(store.read(&blob, 7000, &mut bytes).unwrap(), 3000);
    assert_eq!(&bytes[..3000], &body[7000..]);
    store.checkpoint(18, 1, b"prepared").unwrap();
    store.checkpoint(18, 1, b"prepared").unwrap();
    assert!(store.checkpoint(18, 1, b"conflict").is_err());
    store.checkpoint(18, 2, b"armed").unwrap();
    assert!(store.checkpoint(18, 1, b"prepared").is_err());
    let abandoned = store.reserve(4096).unwrap();
    store.append(abandoned, 0, b"unfinished").unwrap();
    let (mut runtime, _) = mount(runtime.into_device());
    let mut store = runtime.private_blob_store();
    assert_eq!(store.discard_staged_blobs().unwrap(), 1);
    let (revision, data) = store.checkpoint_record(18).unwrap();
    assert_eq!(revision, 2);
    assert_eq!(&**data, b"armed");
    assert_eq!(store.read(&blob, 0, &mut bytes).unwrap(), 4096);
    assert_eq!(&bytes[..], &body[..4096]);
    let next = store.reserve(4096).unwrap();
    assert!(next.0 > abandoned.0);
    runtime.lock(&mut manager, 1).unwrap();
    bytes.fill(5);
    assert_eq!(
        runtime.private_blob_store().read(&blob, 0, &mut bytes),
        Err(Error::Locked)
    );
    assert_eq!(bytes, [0; 4096]);
}

#[test]
fn blob_append_power_loss_never_publishes_mixed_manifest_and_segments() {
    use gen_telephony::private_io::Store;
    use sha2::{Digest, Sha256};
    let (mut runtime, _) = fixture();
    let id = runtime.private_blob_store().reserve(4096).unwrap();
    runtime
        .private_blob_store()
        .append(id, 0, b"first")
        .unwrap();
    let baseline = runtime.into_device();
    for cut in [0, 20, 180] {
        let disk = baseline.clone();
        let fail = disk.remaining.clone();
        fail.set(None);
        let (mut runtime, _) = mount(disk);
        fail.set(Some(cut));
        let outcome = runtime.private_blob_store().append(id, 5, b"last");
        if outcome.is_err() {
            assert!(!runtime.unlocked());
        }
        let disk = runtime.into_device();
        fail.set(None);
        let (mut runtime, _) = mount(disk);
        let old_hash: [u8; 32] = Sha256::digest(b"first").into();
        let new_hash: [u8; 32] = Sha256::digest(b"firstlast").into();
        let mut store = runtime.private_blob_store();
        let (blob, expected) = match store.seal(id, 5, old_hash) {
            Ok(blob) => (blob, &b"first"[..]),
            Err(_) => (store.seal(id, 9, new_hash).unwrap(), &b"firstlast"[..]),
        };
        if outcome.is_ok() {
            assert_eq!(expected, b"firstlast");
        }
        let mut out = [0; 16];
        let n = store.read(&blob, 0, &mut out).unwrap();
        assert_eq!(&out[..n], expected);
    }
}

#[test]
fn preparing_intentions_with_a_warm_current_scope_does_not_reread_the_journal() {
    let (mut runtime, _) = fixture();
    let id = runtime
        .save_outgoing_intent(AppId::Messages, &outgoing())
        .unwrap();
    let disk = runtime.into_device();
    let reads = disk.reads.clone();
    let (mut runtime, mut manager) = mount(disk);
    let before = reads.get();
    runtime.prepare_telephony_intents(AppId::Messages).unwrap();
    assert!(
        reads.get() > before,
        "cold preparation verifies persisted pages"
    );
    let hot = reads.get();
    runtime.prepare_telephony_intents(AppId::Messages).unwrap();
    assert_eq!(
        reads.get(),
        hot,
        "available tokens and valid cache perform no disk reads"
    );
    runtime
        .update_communication_status(id, State::Failed)
        .unwrap();
    let after_commit = reads.get();
    runtime.prepare_telephony_intents(AppId::Messages).unwrap();
    assert_eq!(
        reads.get(),
        after_commit,
        "successful mutations update the warm cache"
    );
    runtime.lock(&mut manager, 1).unwrap();
    runtime
        .unlock(&mut manager, &mut b"journal test password".to_vec(), 2)
        .unwrap();
    let locked = reads.get();
    runtime.prepare_telephony_intents(AppId::Messages).unwrap();
    assert!(reads.get() > locked, "lock invalidates the private cache");
    let hot = reads.get();
    runtime.prepare_telephony_intents(AppId::Messages).unwrap();
    assert_eq!(reads.get(), hot);
}

#[test]
fn operation_reservations_survive_restart_and_retirement_never_reuses_ids() {
    use gen_telephony::{Error, private_io::Store};
    let (mut runtime, _) = fixture();
    let first = runtime
        .private_blob_store()
        .reserve_operations::<7>()
        .unwrap();
    assert!(first.windows(2).all(|w| w[0] + 1 == w[1]));
    let mut out = [8; 64];
    assert_eq!(
        runtime
            .private_blob_store()
            .read_checkpoint(first[0], &mut out)
            .unwrap(),
        None
    );
    assert_eq!(out, [0; 64]);
    runtime
        .private_blob_store()
        .checkpoint(first[0], 1, b"parent references all seven operations")
        .unwrap();
    let (mut runtime, _) = mount(runtime.into_device());
    assert_eq!(
        runtime
            .private_blob_store()
            .read_checkpoint(first[0], &mut out)
            .unwrap(),
        Some((1, b"parent references all seven operations".len()))
    );
    assert_eq!(
        &out[..b"parent references all seven operations".len()],
        b"parent references all seven operations"
    );
    let second = runtime
        .private_blob_store()
        .reserve_operations::<7>()
        .unwrap();
    assert!(second[0] > first[6]);
    assert_eq!(
        runtime.private_blob_store().reserve_operations::<3>(),
        Err(Error::Exhausted)
    );
    runtime
        .private_blob_store()
        .retire_checkpoint(first[0])
        .unwrap();
    runtime
        .private_blob_store()
        .retire_checkpoint(first[0])
        .unwrap();
    assert_eq!(
        runtime
            .private_blob_store()
            .checkpoint(first[0], 2, b"must not revive"),
        Err(Error::Stale)
    );
    let third = runtime
        .private_blob_store()
        .reserve_operations::<3>()
        .unwrap();
    assert!(third[0] > second[6]);
    let old_inventory = runtime.private_blob_store().inventory().unwrap();
    let blob = runtime.private_blob_store().reserve(64).unwrap();
    assert_eq!(
        runtime
            .private_blob_store()
            .discard_if_current(blob, &old_inventory),
        Err(Error::Stale)
    );
    let inventory = runtime.private_blob_store().inventory().unwrap();
    runtime
        .private_blob_store()
        .discard_if_current(blob, &inventory)
        .unwrap();
}

#[test]
fn v2_blob_collections_separate_retained_blobs_and_active_work_with_durable_quotas() {
    use gen_telephony::private_io::Store;
    use sha2::{Digest, Sha256};
    let disk = Disk {
        sectors: vec![[0; SECTOR_SIZE]; 32768],
        remaining: Rc::new(Cell::new(None)),
        reads: Rc::new(Cell::new(0)),
    };
    let store = gen_storage::ObjectStore::format_v2(disk).unwrap();
    let mut runtime = Runtime::mount(store.into_device()).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .provision(&mut manager, &mut b"journal test password".to_vec(), 0)
        .unwrap();
    let mut blobs = Vec::new();
    for n in 0..6u8 {
        let body = [n; 32];
        let mut store = runtime.private_blob_store();
        let id = store.reserve(32).unwrap();
        store.append(id, 0, &body).unwrap();
        let blob = store.seal(id, 32, Sha256::digest(body).into()).unwrap();
        assert_eq!(store.seal(id, 32, blob.sha256).unwrap(), blob);
        blobs.push(blob);
    }
    let first = runtime
        .private_blob_store()
        .reserve_operations::<10>()
        .unwrap();
    let second = runtime
        .private_blob_store()
        .reserve_operations::<10>()
        .unwrap();
    assert!(second[0] > first[9]);
    runtime
        .private_blob_store()
        .checkpoint(first[0], 1, b"durable v2 checkpoint")
        .unwrap();
    let inventory = runtime.private_blob_store().inventory().unwrap();
    assert!(inventory.more_checkpoints);
    assert!(inventory.archives_separate);
    let (mut runtime, mut manager) = mount(runtime.into_device());
    let mut output = [0; 32];
    for (n, blob) in blobs.iter().enumerate() {
        assert_eq!(
            runtime
                .private_blob_store()
                .read(blob, 0, &mut output)
                .unwrap(),
            32
        );
        assert_eq!(output, [n as u8; 32]);
    }
    let mut cursor = None;
    let mut count = 0;
    loop {
        let mut page = [None; 8];
        let (n, next) = runtime
            .private_blob_store()
            .checkpoint_page(cursor, &mut page)
            .unwrap();
        count += n;
        cursor = next;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(count, 20);
    assert_eq!(
        &*runtime
            .private_blob_store()
            .checkpoint_record(first[0])
            .unwrap()
            .1,
        b"durable v2 checkpoint"
    );
    runtime
        .private_blob_store()
        .retire_checkpoint(first[0])
        .unwrap();
    runtime
        .private_blob_store()
        .retire_checkpoint(first[0])
        .unwrap();
    assert!(
        runtime
            .private_blob_store()
            .checkpoint(first[0], 2, b"must not revive")
            .is_err()
    );
    let mut page = [None; 8];
    assert_eq!(
        runtime
            .private_blob_store()
            .archived_blob_page(None, &mut page)
            .unwrap()
            .0,
        6
    );
    runtime.private_blob_store().discard(blobs[0].id).unwrap();
    runtime.private_blob_store().discard(blobs[0].id).unwrap();
    assert!(
        runtime
            .private_blob_store()
            .read(&blobs[0], 0, &mut output)
            .is_err()
    );
    assert_eq!(output, [0; 32]);
    runtime.lock(&mut manager, 1).unwrap();
    assert!(
        runtime
            .private_blob_store()
            .read(&blobs[1], 0, &mut output)
            .is_err()
    );
    assert_eq!(output, [0; 32]);
    let stored = gen_storage::ObjectStore::mount(runtime.into_device()).unwrap();
    assert!(
        stored.keys().count() < 10,
        "blob count must not consume directory entries"
    );
}

const LEGACY_BLOB_BODY: &[u8] = b"retained legacy MMS attachment";
struct BlobMigrationFixture {
    original: Disk,
    blob: gen_telephony::private_io::Blob,
    operation: u64,
}
// Keep one owned Runtime/remount per helper frame. Debug builds retain move
// temporaries for these bounded owners; collecting every phase in the test's
// orchestration frame needlessly keeps more than a megabyte of stack live
// while the actual migration and its authenticated reads execute below it.
fn blob_migration_fixture() -> BlobMigrationFixture {
    use gen_telephony::private_io::Store;
    use sha2::{Digest, Sha256};
    let (mut runtime, _) = fixture();
    let id = runtime.private_blob_store().reserve(4096).unwrap();
    runtime
        .private_blob_store()
        .append(id, 0, LEGACY_BLOB_BODY)
        .unwrap();
    let blob = runtime
        .private_blob_store()
        .seal(
            id,
            LEGACY_BLOB_BODY.len() as u32,
            Sha256::digest(LEGACY_BLOB_BODY).into(),
        )
        .unwrap();
    let operation = runtime
        .private_blob_store()
        .reserve_operations::<1>()
        .unwrap()[0];
    runtime
        .private_blob_store()
        .checkpoint(operation, 7, b"legacy durable operation")
        .unwrap();
    BlobMigrationFixture {
        original: runtime.into_device(),
        blob,
        operation,
    }
}
fn blob_migration_cut(disk: Disk, cut: usize) -> (Disk, Result<(), gen_telephony::Error>) {
    let fault = disk.remaining.clone();
    let (mut runtime, _) = mount(disk);
    fault.set(Some(cut));
    let result = runtime.private_blob_store().migrate_to_collections();
    fault.set(None);
    (runtime.into_device(), result)
}
fn blob_migration_reopen(disk: Disk, fixture: &BlobMigrationFixture, migrated: bool) {
    use gen_telephony::private_io::Store;
    let (mut reopened, _) = mount(disk);
    let mut output = [0; 64];
    assert_eq!(
        reopened
            .private_blob_store()
            .read(&fixture.blob, 0, &mut output)
            .unwrap(),
        LEGACY_BLOB_BODY.len()
    );
    assert_eq!(&output[..LEGACY_BLOB_BODY.len()], LEGACY_BLOB_BODY);
    assert_eq!(
        &*reopened
            .private_blob_store()
            .checkpoint_record(fixture.operation)
            .unwrap()
            .1,
        b"legacy durable operation"
    );
    if migrated {
        assert!(
            reopened
                .private_blob_store()
                .inventory()
                .unwrap()
                .archives_separate
        );
    }
}
fn blob_migration_complete(disk: Disk, fixture: &BlobMigrationFixture) {
    use gen_telephony::private_io::Store;
    let (mut runtime, _) = mount(disk);
    runtime
        .private_blob_store()
        .migrate_to_collections()
        .unwrap();
    runtime
        .private_blob_store()
        .migrate_to_collections()
        .unwrap();
    let inventory = runtime.private_blob_store().inventory().unwrap();
    assert!(inventory.archives_separate);
    assert!(inventory.blobs.iter().all(Option::is_none));
    runtime
        .private_blob_store()
        .checkpoint(fixture.operation, 8, b"updated after migration")
        .unwrap();
    let mut output = [0; 64];
    runtime
        .private_blob_store()
        .read(&fixture.blob, 0, &mut output)
        .unwrap();
    assert_eq!(&output[..LEGACY_BLOB_BODY.len()], LEGACY_BLOB_BODY);
}
fn blob_migration_source_unchanged(fixture: BlobMigrationFixture) {
    let (mut old, _) = mount(fixture.original);
    assert!(
        !old.private_blob_store()
            .inventory()
            .unwrap()
            .archives_separate
    );
    assert_eq!(
        &*old
            .private_blob_store()
            .checkpoint_record(fixture.operation)
            .unwrap()
            .1,
        b"legacy durable operation"
    );
}
#[test]
fn explicit_blob_collection_migration_preserves_aead_and_is_atomic_on_interruption() {
    let fixture = blob_migration_fixture();
    let destination = copy_journal_volume(fixture.original.clone());
    for cut in [0, 17, 160, 300, 600] {
        let (disk, result) = blob_migration_cut(destination.clone(), cut);
        blob_migration_reopen(disk, &fixture, result.is_ok());
        if result.is_err() {
            assert!(matches!(result, Err(gen_telephony::Error::OutcomeUnknown)));
        }
    }
    blob_migration_complete(destination, &fixture);
    blob_migration_source_unchanged(fixture);
}

fn collection_fixture() -> (Runtime<Disk>, ApplicationManager) {
    let disk = gen_storage::ObjectStore::format_v2(Disk {
        sectors: vec![[0; SECTOR_SIZE]; 32768],
        remaining: Rc::new(Cell::new(None)),
        reads: Rc::new(Cell::new(0)),
    })
    .unwrap()
    .into_device();
    let mut runtime = Runtime::mount(disk).unwrap();
    let mut manager = ApplicationManager::new();
    runtime
        .provision(&mut manager, &mut b"journal test password".to_vec(), 0)
        .unwrap();
    (runtime, manager)
}
fn context() -> gen_runtime::communication_store::OutgoingContext {
    gen_runtime::communication_store::OutgoingContext {
        subscription: 1,
        stable_sim: [2; 32],
        modem_identity: [3; 32],
        at: 1,
    }
}

#[test]
fn collection_journal_pages_and_retention_keep_identity_after_payload_removal() {
    use gen_app_contract::telephony_request::IntentId;
    let (mut runtime, _) = collection_fixture();
    let mut ids = Vec::new();
    for i in 1..=9 {
        let intent = IntentId::from_bytes([i; 16]).unwrap();
        let saved = runtime
            .save_outgoing_intent_identified(AppId::Messages, intent, &outgoing(), context())
            .unwrap();
        assert!(saved.created);
        ids.push(saved.id);
    }
    let manifest = runtime.communication_scan_manifest().unwrap();
    let first = runtime.scan_communication_pages(&manifest, None).unwrap();
    assert_eq!(first.pages.iter().flatten().count(), 8);
    let second = runtime
        .scan_communication_pages(&manifest, first.next)
        .unwrap();
    assert_eq!(second.pages.iter().flatten().count(), 1);
    assert!(
        runtime
            .read_communication_scan_page(&manifest, first.pages[0].unwrap())
            .unwrap()[0]
            .id
            == ids[0]
    );
    assert_eq!(
        runtime.purge_communication_record(ids[0]),
        Err(AppError::Busy)
    );
    runtime
        .update_communication_status(ids[0], State::Failed)
        .unwrap();
    assert_eq!(
        runtime.purge_communication_record(ids[0]),
        Err(AppError::Busy),
        "pending notification retains payload"
    );
    runtime.ack_communication_notification(ids[0]).unwrap();
    let baseline = runtime.into_device();
    for cut in [0, 25, 200] {
        let disk = baseline.clone();
        let fault = disk.remaining.clone();
        let (mut runtime, _) = mount(disk);
        fault.set(Some(cut));
        let result = runtime.purge_communication_record(ids[0]);
        fault.set(None);
        let (mut runtime, _) = mount(runtime.into_device());
        if result.is_err() && runtime.read_communication_record(ids[0]).is_ok() {
            runtime.purge_communication_record(ids[0]).unwrap();
        }
        assert!(matches!(
            runtime.read_communication_record(ids[0]),
            Err(AppError::NotFound)
        ));
        let intent = IntentId::from_bytes([1; 16]).unwrap();
        let retry = runtime
            .save_outgoing_intent_identified(AppId::Messages, intent, &outgoing(), context())
            .unwrap();
        assert!(!retry.created);
        assert_eq!(retry.id, ids[0]);
        assert_eq!(retry.state, State::Failed);
        let altered = Request::Sms {
            number: Text::literal("987"),
            text: Text::literal("different"),
        };
        assert!(matches!(
            runtime.save_outgoing_intent_identified(AppId::Messages, intent, &altered, context()),
            Err(AppError::Invalid)
        ));
        assert!(
            runtime
                .scan_communication_pages(&manifest, first.next)
                .is_err()
        );
        let fresh = IntentId::from_bytes([20; 16]).unwrap();
        let next = runtime
            .save_outgoing_intent_identified(AppId::Messages, fresh, &outgoing(), context())
            .unwrap();
        assert!(next.created && next.id.value() > ids[8].value());
    }
}

struct MigrationFixture {
    original: Disk,
    id: gen_runtime::communication_store::JournalId,
    second: gen_runtime::communication_store::JournalId,
    manifest: gen_runtime::communication_store::CommunicationScanManifest,
    page: gen_runtime::communication_store::CommunicationPage,
}
// Keep owned Runtime/ObjectStore values in separate helper frames. Their
// directory snapshots are deliberately large; test orchestration must not
// multiply those stack residents across every remount in a debug build.
fn migration_fixture() -> MigrationFixture {
    use gen_app_contract::telephony_request::IntentId;
    let (mut old, _) = fixture();
    let intent = IntentId::from_bytes([17; 16]).unwrap();
    let id = old
        .save_outgoing_intent_identified(AppId::Messages, intent, &outgoing(), context())
        .unwrap()
        .id;
    old.update_communication_status(id, State::Failed).unwrap();
    let second = old.save_incoming_call(context(), State::Missed).unwrap();
    let manifest = old.communication_scan_manifest().unwrap();
    let page = old.scan_communication_pages(&manifest, None).unwrap().pages[0].unwrap();
    MigrationFixture {
        original: old.into_device(),
        id,
        second,
        manifest,
        page,
    }
}
fn copy_journal_volume(original: Disk) -> Disk {
    let mut source = gen_storage::ObjectStore::mount(original).unwrap();
    source
        .copy_v1_to_v2(
            Disk {
                sectors: vec![[0; SECTOR_SIZE]; 32768],
                remaining: Rc::new(Cell::new(None)),
                reads: Rc::new(Cell::new(0)),
            },
            || true,
        )
        .unwrap()
        .into_device()
}
fn migration_advance(disk: Disk) -> Disk {
    let (mut runtime, _) = mount(disk);
    assert!(!runtime.migrate_communication_collections_step().unwrap());
    runtime.into_device()
}
fn migration_cut(disk: Disk, cut: usize) -> Disk {
    let fault = disk.remaining.clone();
    let (mut runtime, _) = mount(disk);
    fault.set(Some(cut));
    let _ = runtime.migrate_communication_collections_step();
    fault.set(None);
    runtime.into_device()
}
fn migration_resume(disk: Disk, fixture: &MigrationFixture) {
    use gen_app_contract::telephony_request::IntentId;
    let (mut runtime, _) = mount(disk);
    assert_eq!(
        runtime
            .read_communication_record(fixture.id)
            .unwrap()
            .text
            .as_str(),
        "private outgoing text"
    );
    assert_eq!(
        runtime
            .read_communication_record(fixture.second)
            .unwrap()
            .state,
        State::Missed
    );
    let mut complete = false;
    for _ in 0..8 {
        if runtime.migrate_communication_collections_step().unwrap() {
            complete = true;
            break;
        }
    }
    assert!(complete);
    assert!(
        runtime
            .read_communication_scan_page(&fixture.manifest, fixture.page)
            .is_err()
    );
    let retry = runtime
        .save_outgoing_intent_identified(
            AppId::Messages,
            IntentId::from_bytes([17; 16]).unwrap(),
            &outgoing(),
            context(),
        )
        .unwrap();
    assert!(!retry.created && retry.id == fixture.id);
    assert!(
        runtime
            .pending_communication_notification()
            .unwrap()
            .is_some()
    );
}
fn migration_source_unchanged(fixture: MigrationFixture) {
    let (mut old, _) = mount(fixture.original);
    assert_eq!(
        old.read_communication_record(fixture.id).unwrap().state,
        State::Failed
    );
    assert!(
        old.read_communication_scan_page(&fixture.manifest, fixture.page)
            .is_ok()
    );
}
#[test]
fn explicit_journal_migration_resumes_copy_verify_and_publication_after_power_loss() {
    let fixture = migration_fixture();
    let mut baseline = migration_advance(copy_journal_volume(fixture.original.clone()));
    // Initial stage, copy, verify, publication are distinct transactions.
    for (phase, cut) in [0, 25, 130].into_iter().enumerate() {
        migration_resume(migration_cut(baseline.clone(), cut), &fixture);
        if phase != 2 {
            baseline = migration_advance(baseline);
        }
    }
    migration_source_unchanged(fixture);
}

#[test]
fn journal_migration_refuses_changed_source_and_abort_preserves_newer_data() {
    let (mut old, _) = fixture();
    let id = old
        .save_outgoing_intent(AppId::Messages, &outgoing())
        .unwrap();
    let disk = copy_journal_volume(old.into_device());
    let (mut runtime, _) = mount(disk);
    assert!(!runtime.migrate_communication_collections_step().unwrap());
    runtime
        .update_communication_status(id, State::Failed)
        .unwrap();
    assert_eq!(
        runtime.migrate_communication_collections_step(),
        Err(AppError::Busy)
    );
    runtime.abort_communication_collection_migration().unwrap();
    for _ in 0..8 {
        if runtime.migrate_communication_collections_step().unwrap() {
            break;
        }
    }
    assert!(runtime.migrate_communication_collections_step().unwrap());
    assert_eq!(
        runtime.read_communication_record(id).unwrap().state,
        State::Failed
    );
}
