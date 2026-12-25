use gen_app_contract::{AppError, AppId, Text, telephony_request::Request};
use gen_apps::ApplicationManager;
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::{
    Runtime,
    communication_store::{JournalId, OutgoingContext, State},
    delivery_store::{DeliveryCorrelation, RETENTION_SECONDS},
};
use gen_telephony::{MessageId, OperationId, SegmentAccepted, SubscriptionId, Ticket, sms};
use std::{cell::Cell, rc::Rc};
const UTC: u64 = 1_794_746_096; // 2026-11-15 12:34:56 UTC (independent calendar fixture).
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
    fn write_sector(&mut self, n: u64, b: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        if let Some(left) = self.remaining.get() {
            if left == 0 {
                return Err(DeviceError::Failed);
            }
            self.remaining.set(Some(left - 1));
        }
        *self
            .sectors
            .get_mut(n as usize)
            .ok_or(DeviceError::Bounds)? = *b;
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
    let mut r = Runtime::format(Disk {
        sectors: vec![[0; SECTOR_SIZE]; 8192],
        remaining: Rc::new(Cell::new(None)),
        reads: Rc::new(Cell::new(0)),
    })
    .unwrap();
    let mut m = ApplicationManager::new();
    r.provision(&mut m, &mut b"delivery test password".to_vec(), 0)
        .unwrap();
    (r, m)
}
fn mount(d: Disk) -> (Runtime<Disk>, ApplicationManager) {
    let mut r = Runtime::mount(d).unwrap();
    let mut m = ApplicationManager::new();
    r.unlock(&mut m, &mut b"delivery test password".to_vec(), 0)
        .unwrap();
    (r, m)
}
fn intent(r: &mut Runtime<Disk>, sim: u8) -> JournalId {
    r.save_outgoing_intent_for(
        AppId::Messages,
        &Request::Sms {
            number: Text::literal("+1234567890"),
            text: Text::literal("secret delivery text"),
        },
        OutgoingContext {
            subscription: sim as u64,
            stable_sim: [sim; 32],
            modem_identity: [9; 32],
            at: 5,
        },
    )
    .unwrap()
}
fn accepted(id: JournalId, sim: u8, part: u8, total: u8, mr: u8) -> SegmentAccepted {
    SegmentAccepted {
        ticket: Ticket {
            operation: OperationId::from_raw(id.value() * 8 + part as u64).unwrap(),
            subscription: SubscriptionId::from_raw(sim as u64).unwrap(),
            modem_epoch: 3,
        },
        message: MessageId::from_raw(id.value()).unwrap(),
        part,
        total,
        reference: mr,
    }
}
fn report(mr: u8, status: u8) -> Vec<u8> {
    let mut bytes = vec![0; 176];
    let n = sms::decode_hex(
        b"02040A912143658709621151214365006211512153650000",
        &mut bytes,
    )
    .unwrap();
    bytes.truncate(n);
    bytes[1] = mr;
    *bytes.last_mut().unwrap() = status;
    bytes
}
#[test]
fn tracking_outlives_execution_slots_reboots_and_no_report_never_delivers() {
    let (mut r, _) = fixture();
    let mut ids = Vec::new();
    for i in 0..20 {
        let id = intent(&mut r, 1);
        let receipt = accepted(id, 1, 1, 1, i);
        assert!(!r.communication_delivery_reference_pending(id).unwrap());
        r.save_segment_acceptance(id, receipt, Some(UTC)).unwrap();
        assert!(r.communication_delivery_reference_pending(id).unwrap());
        r.update_communication_status(id, State::InFlight).unwrap();
        r.update_communication_status(id, State::Submitted).unwrap();
        ids.push(id);
    }
    assert_eq!(r.reserve_sms_reference([1; 32]).unwrap(), 1);
    assert_eq!(r.reserve_sms_reference([2; 32]).unwrap(), 2);
    let disk = r.into_device();
    let bytes = disk.sectors.iter().flatten().copied().collect::<Vec<_>>();
    for secret in [
        b"secret delivery text".as_slice(),
        b"+1234567890".as_slice(),
    ] {
        assert!(!bytes.windows(secret.len()).any(|w| w == secret));
    }
    let reads = disk.reads.clone();
    let (mut r, mut m) = mount(disk);
    assert_eq!(r.reserve_sms_reference([1; 32]).unwrap(), 3);
    assert_eq!(r.pending_delivery_update().unwrap(), None);
    let warm_reads = reads.get();
    for _ in 0..32 {
        assert_eq!(r.pending_delivery_update().unwrap(), None);
    }
    assert_eq!(
        reads.get(),
        warm_reads,
        "warm polling must not read storage"
    );
    assert_eq!(
        r.save_delivery_report([1; 32], &report(19, 0), Some(UTC + 60))
            .unwrap(),
        DeliveryCorrelation::Matched {
            journal: ids[19],
            state: State::Delivered
        }
    );
    assert_eq!(
        r.pending_delivery_update().unwrap(),
        Some((ids[19], State::Delivered))
    );
    assert_eq!(
        r.acknowledge_delivery_update(ids[19], State::Delivered),
        Err(AppError::StaleInstance)
    );
    // Crash between DLR storage and journal update preserves pending publication.
    let (mut r, _) = mount(r.into_device());
    assert_eq!(
        r.pending_delivery_update().unwrap(),
        Some((ids[19], State::Delivered))
    );
    r.update_communication_status(ids[19], State::Delivered)
        .unwrap();
    r.acknowledge_delivery_update(ids[19], State::Delivered)
        .unwrap();
    assert_eq!(
        r.expire_delivery_tracking(UTC + RETENTION_SECONDS + 61)
            .unwrap(),
        20
    );
    for id in &ids[..19] {
        assert_eq!(
            r.read_communication_record(*id).unwrap().state,
            State::Submitted
        );
    }
    assert_eq!(
        r.read_communication_record(ids[19]).unwrap().state,
        State::Delivered
    );
    r.lock(&mut m, 1).unwrap();
    assert_eq!(r.reserve_sms_reference([1; 32]), Err(AppError::Locked));
    assert_eq!(
        r.save_delivery_report([1; 32], &report(1, 0), None),
        Err(AppError::Locked)
    );
}
#[test]
fn reports_are_correlated_per_sim_and_all_parts_or_remain_unknown() {
    let (mut r, mut manager) = fixture();
    let id = intent(&mut r, 1);
    // A delivery report may win the race with its durable +CMGS mapping.
    assert_eq!(
        r.save_delivery_report([1; 32], &report(4, 0), Some(UTC + 60))
            .unwrap(),
        DeliveryCorrelation::Unmatched
    );
    r.save_segment_acceptance(id, accepted(id, 1, 1, 2, 4), Some(UTC))
        .unwrap();
    assert_eq!(r.pending_delivery_update().unwrap(), None);
    r.save_segment_acceptance(id, accepted(id, 1, 2, 2, 5), Some(UTC))
        .unwrap();
    r.update_communication_status(id, State::InFlight).unwrap();
    r.update_communication_status(id, State::Submitted).unwrap();
    assert_eq!(
        r.save_delivery_report([2; 32], &report(5, 0), Some(UTC + 60))
            .unwrap(),
        DeliveryCorrelation::Unmatched
    );
    assert_eq!(r.pending_delivery_update().unwrap(), None);
    assert_eq!(
        r.save_delivery_report([1; 32], &report(5, 0), Some(UTC + 60))
            .unwrap(),
        DeliveryCorrelation::Matched {
            journal: id,
            state: State::Delivered
        }
    );
    let other = intent(&mut r, 2);
    r.save_segment_acceptance(other, accepted(other, 2, 1, 1, 7), None)
        .unwrap();
    assert_eq!(
        r.save_delivery_report([2; 32], &report(7, 0), None)
            .unwrap(),
        DeliveryCorrelation::Ambiguous
    );
    let reused = intent(&mut r, 1);
    r.save_segment_acceptance(reused, accepted(reused, 1, 1, 1, 4), Some(UTC))
        .unwrap();
    assert_eq!(
        r.save_delivery_report([1; 32], &report(4, 0), Some(UTC + 60))
            .unwrap(),
        DeliveryCorrelation::Ambiguous
    );
    assert_eq!(
        r.save_delivery_report([1; 32], &[2, 4], None),
        Err(AppError::Invalid)
    );
    assert_eq!(
        r.save_delivery_report([0; 32], &report(4, 0), None),
        Err(AppError::Invalid)
    );
    assert_eq!(
        r.save_delivery_report([1; 32], &report(8, 0), Some(12)),
        Err(AppError::Invalid)
    );
    let failed = intent(&mut r, 3);
    r.save_segment_acceptance(failed, accepted(failed, 3, 1, 1, 9), Some(UTC))
        .unwrap();
    assert_eq!(
        r.save_delivery_report([3; 32], &report(9, 0x40), Some(UTC + 60))
            .unwrap(),
        DeliveryCorrelation::Matched {
            journal: failed,
            state: State::Failed
        }
    );
    // A live outbox keeps a monotonic floor when changing authenticated vault
    // scopes; the new scope must durably skip to it, never reset the outbox.
    let account = |n| gen_system::account::VerifiedAccount {
        id: gen_system::account::AccountId([n; 32]),
    };
    r.bind_account(&mut manager, account(1), 1).unwrap();
    assert_eq!(r.reserve_sms_reference_at_least([1; 32], 100).unwrap(), 100);
    r.bind_account(&mut manager, account(2), 2).unwrap();
    assert_eq!(r.reserve_sms_reference_at_least([1; 32], 101).unwrap(), 101);
    r.bind_account(&mut manager, account(1), 3).unwrap();
    assert_eq!(r.reserve_sms_reference_at_least([1; 32], 102).unwrap(), 102);
    assert_eq!(
        r.reserve_sms_reference_at_least([1; 32], 0),
        Err(AppError::Invalid)
    );
}
#[test]
fn incomplete_delivery_write_never_publishes_ack_and_durable_concat_is_not_reused() {
    let (mut r, _) = fixture();
    assert_eq!(r.reserve_sms_reference([1; 32]).unwrap(), 1);
    let id = intent(&mut r, 1);
    r.save_segment_acceptance(id, accepted(id, 1, 1, 1, 4), Some(UTC))
        .unwrap();
    r.update_communication_status(id, State::InFlight).unwrap();
    r.update_communication_status(id, State::Submitted).unwrap();
    let disk = r.into_device();
    let control = disk.remaining.clone();
    let (mut r, _) = mount(disk);
    control.set(Some(0));
    assert_eq!(
        r.save_delivery_report([1; 32], &report(4, 0), Some(UTC + 60)),
        Err(AppError::Storage)
    );
    assert_eq!(r.pending_delivery_update(), Err(AppError::Locked));
    let disk = r.into_device();
    control.set(None);
    let (mut r, _) = mount(disk);
    assert_eq!(r.pending_delivery_update().unwrap(), None);
    assert_eq!(r.reserve_sms_reference([1; 32]).unwrap(), 2);
    assert_eq!(
        r.read_communication_record(id).unwrap().state,
        State::Submitted
    );
    r.save_delivery_report([1; 32], &report(4, 0), Some(UTC + 60))
        .unwrap();
    assert_eq!(
        r.pending_delivery_update().unwrap(),
        Some((id, State::Delivered))
    );
}

fn delivered(pdu: &sms::SubmitPdu) -> Vec<u8> {
    let p = pdu.as_bytes();
    let address = 2 + (p[2] as usize).div_ceil(2);
    let mut wire = vec![p[0] & 0x40];
    wire.extend_from_slice(&p[2..2 + address]);
    wire.extend_from_slice(&p[2 + address..4 + address]);
    wire.extend_from_slice(&[0x62, 0x11, 0x51, 0x21, 0x43, 0x65, 0]);
    wire.extend_from_slice(&p[4 + address..]);
    wire
}
fn receive(r: &mut Runtime<Disk>, sim: u8, tpdu: &[u8]) -> JournalId {
    let message = sms::decode_deliver(tpdu).unwrap();
    r.save_received_sms(gen_runtime::communication_store::IncomingSms {
        subscription: sim as u64,
        stable_sim: [sim; 32],
        modem_identity: [8; 32],
        tpdu,
        origin: message.origin.as_str(),
        text: message.text.as_str(),
        at: 7,
    })
    .unwrap()
}
#[test]
fn multipart_reconstructs_after_reboot_without_mixing_sim_or_reused_reference() {
    let (mut r, _) = fixture();
    let text = "界".repeat(200);
    let mut parts = sms::encode_multipart("+1234567890", &text, 73, false).unwrap();
    let mut wires = Vec::new();
    for i in 0..parts.len() {
        wires.push(delivered(&parts.take(i).unwrap()));
    }
    let first = receive(&mut r, 1, &wires[0]);
    assert!(r.read_assembled_sms(first).unwrap().is_none());
    for wire in &wires[1..] {
        receive(&mut r, 2, wire);
    }
    assert!(r.read_assembled_sms(first).unwrap().is_none());
    let mut latest = first;
    for wire in &wires[1..] {
        latest = receive(&mut r, 1, wire);
    }
    let (mut r, mut m) = mount(r.into_device());
    let assembled = r.read_assembled_sms(latest).unwrap().unwrap();
    assert_eq!((assembled.first, assembled.latest), (first, latest));
    assert_eq!(assembled.text.as_str(), text);
    assert_eq!(
        r.read_assembled_sms(first).unwrap().unwrap().text.as_str(),
        text
    );
    let projection = r
        .communication(
            &m,
            gen_app_contract::communication::Command::OpenNotification(
                gen_app_contract::notifications::Target::Conversation {
                    subscription: 1,
                    conversation: first.value(),
                },
            ),
        )
        .unwrap();
    let page = projection.history.as_ref().unwrap();
    let entries: Vec<_> = page.entries.iter().flatten().collect();
    assert_eq!(entries.len(), 2);
    assert!(
        entries
            .iter()
            .all(|entry| entry.id.value == first.value() && !entry.partial)
    );
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.text.as_str())
            .collect::<String>(),
        text
    );
    assert!(page.next.is_none());
    // A different part-one body with the same concat reference invalidates the
    // cached complete view at the new journal revision, rather than silently mix.
    let p = sms::encode_submit(
        "+1234567890",
        "different",
        sms::SubmitOptions {
            concatenation: Some(sms::Concatenation {
                reference: 73,
                total: wires.len() as u8,
                part: 1,
                wide: true,
            }),
            ..Default::default()
        },
    )
    .unwrap();
    receive(&mut r, 1, &delivered(&p));
    assert!(r.read_assembled_sms(first).unwrap().is_none());
    r.lock(&mut m, 1).unwrap();
    assert!(matches!(r.read_assembled_sms(first), Err(AppError::Locked)));
}
