use gen_app_contract::AppError;
use gen_apps::ApplicationManager;
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::{Runtime, communication_store::IncomingSms};
use std::{cell::Cell, rc::Rc};

#[derive(Clone)]
struct Disk {
    sectors: Vec<[u8; SECTOR_SIZE]>,
    fail: Rc<Cell<bool>>,
}
impl BlockDevice for Disk {
    fn sector_count(&self) -> u64 {
        self.sectors.len() as u64
    }
    fn read_sector(&mut self, n: u64, out: &mut [u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        *out = *self.sectors.get(n as usize).ok_or(DeviceError::Bounds)?;
        Ok(())
    }
    fn write_sector(&mut self, n: u64, bytes: &[u8; SECTOR_SIZE]) -> Result<(), DeviceError> {
        if self.fail.get() {
            return Err(DeviceError::Failed);
        }
        *self
            .sectors
            .get_mut(n as usize)
            .ok_or(DeviceError::Bounds)? = *bytes;
        Ok(())
    }
    fn flush(&mut self) -> Result<(), DeviceError> {
        if self.fail.get() {
            Err(DeviceError::Failed)
        } else {
            Ok(())
        }
    }
}
fn fixture() -> (Runtime<Disk>, Rc<Cell<bool>>) {
    let fail = Rc::new(Cell::new(false));
    let mut runtime = Runtime::format(Disk {
        sectors: vec![[0; SECTOR_SIZE]; 8192],
        fail: fail.clone(),
    })
    .unwrap();
    runtime
        .provision(
            &mut ApplicationManager::new(),
            &mut b"delivery fixture".to_vec(),
            0,
        )
        .unwrap();
    (runtime, fail)
}
fn reopen(disk: Disk) -> Runtime<Disk> {
    let mut runtime = Runtime::mount(disk).unwrap();
    runtime
        .unlock(
            &mut ApplicationManager::new(),
            &mut b"delivery fixture".to_vec(),
            0,
        )
        .unwrap();
    runtime
}
fn received<'a>(tpdu: &'a [u8]) -> IncomingSms<'a> {
    IncomingSms {
        subscription: 1,
        stable_sim: [1; 32],
        modem_identity: [2; 32],
        tpdu,
        origin: "+33123456789",
        text: "private receipt",
        at: 42,
    }
}

// Kept from the pure Center suite, now using the production journal reader so
// internal authentication/dedup fields never need a public fixture constructor.
#[test]
fn journal_notifications_do_not_expose_content_or_turn_history_into_live_calls() {
    use gen_app_contract::notifications::{Activation, Origin, Target};
    use gen_runtime::{
        communication_store::{Kind, State},
        notifications::Center,
    };
    let (mut runtime, _) = fixture();
    let id = runtime
        .save_received_sms(IncomingSms {
            subscription: 2,
            stable_sim: [3; 32],
            modem_identity: [4; 32],
            tpdu: &[1, 2, 3],
            origin: "+33612345678",
            text: "Private\nmessage",
            at: 100,
        })
        .unwrap();
    let mut record = runtime.read_communication_record(id).unwrap();
    let mut center = Center::default();
    assert!(center.publish_communication(&record).unwrap());
    assert!(!center.publish_communication(&record).unwrap());
    let projected = center.project(true, 3);
    let sms = projected.entries[0].as_ref().unwrap();
    assert_eq!(sms.title.as_str(), "Nouveau message");
    assert!(!sms.body.as_str().contains("Private"));
    assert!(!sms.body.as_str().contains("336"));
    assert_eq!(sms.origin(), Origin::System);
    record.kind = Kind::IncomingCall;
    record.state = State::Ringing;
    assert!(!center.publish_communication(&record).unwrap());
    record.state = State::Missed;
    assert!(center.publish_communication(&record).unwrap());
    let roundtrip = Center::decode(&center.encode().unwrap()).unwrap();
    let authorized = roundtrip.project(true, 3);
    let private_call = authorized.entries[0].as_ref().unwrap();
    let expected_target = Target::CallHistory {
        subscription: 2,
        entry: 1,
    };
    assert_eq!(private_call.target, expected_target);
    assert_eq!(private_call.origin(), Origin::System);
    let projected = roundtrip.project(false, 4);
    let call = projected.entries[0].as_ref().unwrap();
    assert_eq!(
        call.target,
        Target::Summary {
            origin: Origin::System,
        }
    );
    assert_eq!(call.origin(), private_call.origin());
    assert!(!call.private && call.body.is_empty() && !call.target.valid());
    assert_eq!(
        roundtrip.activate(call.token, 4, false),
        Ok(Activation::Authenticate(expected_target))
    );
    runtime.save_notifications(&roundtrip).unwrap();
    let mut manager = ApplicationManager::new();
    runtime.lock(&mut manager, 1).unwrap();
    assert!(matches!(
        runtime.load_notifications(),
        Err(AppError::Locked)
    ));
    runtime
        .unlock(&mut manager, &mut b"delivery fixture".to_vec(), 2)
        .unwrap();
    let reloaded = runtime.load_notifications().unwrap();
    let authenticated = reloaded.project(true, 5);
    let restored = authenticated.entries[0].as_ref().unwrap();
    assert_eq!(restored.target, expected_target);
    assert_eq!(restored.origin(), Origin::System);
    assert!(!matches!(restored.target, Target::Call { .. }));
    assert_eq!(
        reloaded.activate(call.token, 5, true),
        Err(AppError::StaleInstance)
    );
    assert_eq!(
        reloaded.activate(restored.token, 5, true),
        Ok(Activation::Open(expected_target))
    );
}

#[test]
fn crash_between_center_commit_and_ack_recovers_exactly_one_notification() {
    let (mut runtime, fail) = fixture();
    let id = runtime.save_received_sms(received(&[1, 2, 3])).unwrap();
    let mut center = runtime.load_notifications().unwrap();
    assert!(
        center
            .publish_communication(&runtime.read_communication_record(id).unwrap())
            .unwrap()
    );
    runtime.save_notifications(&center).unwrap();
    let token = center.project(true, 1).entries[0].as_ref().unwrap().token;
    fail.set(true);
    assert_eq!(
        runtime.ack_communication_notification(id),
        Err(AppError::Storage)
    );
    fail.set(false);
    let mut runtime = reopen(runtime.into_device());
    assert_eq!(
        runtime.pending_communication_notification().unwrap(),
        Some(id)
    );
    let mut center = runtime.load_notifications().unwrap();
    assert!(
        !runtime
            .deliver_communication_notification(id, &mut center, true, true)
            .unwrap()
    );
    let projection = center.project(true, 1);
    let record = projection.entries[0].as_ref().unwrap();
    assert_eq!(record.count, 1);
    assert_eq!(record.token, token);
    assert!(
        runtime
            .pending_communication_notification()
            .unwrap()
            .is_none()
    );
    let mut runtime = reopen(runtime.into_device());
    assert!(
        runtime
            .pending_communication_notification()
            .unwrap()
            .is_none()
    );
    assert_eq!(
        runtime
            .load_notifications()
            .unwrap()
            .project(true, 1)
            .entries
            .iter()
            .flatten()
            .count(),
        1
    );
}

#[test]
fn failed_center_write_keeps_durable_fact_and_policy_suppression_does_not_block_following() {
    let (mut runtime, fail) = fixture();
    let id = runtime.save_received_sms(received(&[5, 6])).unwrap();
    let mut center = runtime.load_notifications().unwrap();
    fail.set(true);
    assert_eq!(
        runtime.deliver_communication_notification(id, &mut center, true, true),
        Err(AppError::Storage)
    );
    assert!(!runtime.unlocked());
    fail.set(false);
    let mut runtime = reopen(runtime.into_device());
    assert_eq!(
        runtime.pending_communication_notification().unwrap(),
        Some(id)
    );
    let second = runtime.save_received_sms(received(&[7, 8])).unwrap();
    let mut center = runtime.load_notifications().unwrap();
    assert!(center.project(true, 1).entries.iter().all(Option::is_none));
    assert!(
        !runtime
            .deliver_communication_notification(id, &mut center, false, true)
            .unwrap()
    );
    assert_eq!(
        runtime.pending_communication_notification().unwrap(),
        Some(second)
    );
    assert!(
        runtime
            .deliver_communication_notification(second, &mut center, true, true)
            .unwrap()
    );
    assert!(
        runtime
            .pending_communication_notification()
            .unwrap()
            .is_none()
    );
    let record = runtime.read_communication_record(id).unwrap();
    assert_eq!(record.text.as_str(), "private receipt");
}
