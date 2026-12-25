use gen_app_contract::{AppError, Resource, notifications::Target};
use gen_apps::ApplicationManager;
use gen_hal::services::{BlockDevice, DeviceError, SECTOR_SIZE};
use gen_runtime::mms_transport as bridge;
use gen_runtime::{
    Runtime,
    communication_store::{OutgoingContext, State},
};
use gen_telephony::{
    carrier::*,
    mms::{
        self,
        stream::{Event, Request, StreamTicket, Transport},
    },
    private_io::{Blob, Store},
    *,
};
use sha2::{Digest, Sha256};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};
const SEND: &[u8] =
    b"\x8c\x80\x98T1\0\x8d\x93\x89\x01\x81\x97+123/TYPE=PLMN\0\x84\xa3\x01\x01\x02\x83hi";
const CONFIRM: &[u8] = b"\x8c\x81\x98T1\0\x8d\x93\x92\x80\x8bserver-id\0";
const RECEIVE: &[u8] =
    b"\x8c\x84\x98T1\0\x8d\x93\x8bserver-id\0\x85\x01\x01\x84\xa3\x01\x01\x02\x83hi";
const NOTIFICATION: &[u8] =
    b"\x8c\x82\x98T1\0\x8d\x93\x8a\x80\x8e\x01\x64\x88\x03\x81\x01\x3c\x83http://mmsc.example/id\0";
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
fn fixture() -> (Runtime<Disk>, ApplicationManager, Rc<Cell<bool>>) {
    let fail = Rc::new(Cell::new(false));
    let mut r = Runtime::format(Disk {
        sectors: vec![[0; SECTOR_SIZE]; 8192],
        fail: fail.clone(),
    })
    .unwrap();
    let mut manager = ApplicationManager::new();
    r.provision(&mut manager, &mut b"MMS fixture password".to_vec(), 0)
        .unwrap();
    (r, manager, fail)
}
fn mount(disk: Disk) -> (Runtime<Disk>, ApplicationManager) {
    let mut r = Runtime::mount(disk).unwrap();
    let mut manager = ApplicationManager::new();
    r.unlock(&mut manager, &mut b"MMS fixture password".to_vec(), 0)
        .unwrap();
    (r, manager)
}
fn admission() -> Admission {
    let mut s = Snapshot::EMPTY;
    s.first_unlock_done = true;
    s.locked = false;
    s.allowed = true;
    s.modem_epoch = 2;
    s.subscriptions[0] = Some(Subscription {
        id: SubscriptionId::from_raw(1).unwrap(),
        kind: SimKind::Physical { slot: 0 },
        sim: SimState::Ready,
        pin_remaining: None,
        puk_remaining: None,
        registration: Registration::Home,
        radio_enabled: true,
        capabilities: Capabilities::default(),
    });
    Admission::from_snapshot(
        &s,
        &SubscriptionIdentity {
            stable_sim: [1; 32],
            modem_identity: [2; 32],
        },
        SubscriptionId::from_raw(1).unwrap(),
    )
    .unwrap()
}
fn profile(a: &Admission) -> Profile {
    Profile::new(
        a.binding(),
        1,
        "mms",
        Roles::one(Role::Mms),
        IpFamily::Dual,
        None,
        Some(
            MmsSettings::new(
                HttpUrl::new("http://mmsc.example/mm1").unwrap(),
                None,
                307200,
            )
            .unwrap(),
        ),
    )
    .unwrap()
}
#[derive(Default)]
struct Wire {
    starts: Vec<StreamTicket>,
    events: VecDeque<(Event, Vec<u8>)>,
    writes: Vec<u8>,
    cancels: usize,
}
#[derive(Clone, Default)]
struct Peer(Rc<RefCell<Wire>>);
impl Transport for Peer {
    fn begin(&mut self, t: StreamTicket, _: Request<'_>) -> Result<(), Error> {
        let mut w = self.0.borrow_mut();
        w.starts.push(t);
        w.writes.clear();
        Ok(())
    }
    fn write(&mut self, _: StreamTicket, offset: u32, bytes: &[u8]) -> Result<usize, Error> {
        let mut w = self.0.borrow_mut();
        if w.writes.len() != offset as usize {
            return Err(Error::Invalid);
        }
        w.writes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn poll(&mut self, out: &mut [u8]) -> Result<Option<Event>, Error> {
        let Some((event, data)) = self.0.borrow_mut().events.pop_front() else {
            return Ok(None);
        };
        out[..data.len()].copy_from_slice(&data);
        Ok(Some(event))
    }
    fn cancel(&mut self, _: StreamTicket) {
        self.0.borrow_mut().cancels += 1;
    }
}
fn respond(peer: &Peer, pdu: &[u8]) {
    let mut w = peer.0.borrow_mut();
    let ticket = *w.starts.last().unwrap();
    w.events.push_back((
        Event::Head {
            ticket,
            status: 200,
            mms: true,
            length: pdu.len() as u32,
        },
        vec![],
    ));
    if !pdu.is_empty() {
        w.events.push_back((
            Event::Data {
                ticket,
                length: pdu.len(),
            },
            pdu.to_vec(),
        ));
    }
    w.events.push_back((Event::End { ticket }, vec![]));
}
fn blob(r: &mut Runtime<Disk>, data: &[u8]) -> Blob {
    let mut store = r.private_blob_store();
    let id = store.reserve(data.len() as u32).unwrap();
    store.append(id, 0, data).unwrap();
    store
        .seal(id, data.len() as u32, Sha256::digest(data).into())
        .unwrap()
}
fn operation(r: &mut Runtime<Disk>) -> u64 {
    r.private_blob_store().reserve_operations::<1>().unwrap()[0]
}

#[test]
fn received_parts_are_journaled_before_ack_and_read_only_after_authorization() {
    let (mut r, mut manager, _) = fixture();
    let a = admission();
    let p = profile(&a);
    let peer = Peer::default();
    let op = operation(&mut r);
    let mut owner = bridge::Journaled::incoming(
        peer.clone(),
        &mut r,
        &manager,
        op,
        &a,
        &p,
        NOTIFICATION,
        mms::RetrievalMode::Immediate,
        10,
        || true,
    )
    .unwrap();
    let id = owner.id();
    assert!(peer.0.borrow().starts.is_empty());
    assert_eq!(
        r.read_mms_detail(&manager, id).unwrap().state,
        State::PendingDownload
    );
    assert!(r.read_mms_detail(&manager, id).unwrap().content.is_none());
    let mut center = r.load_notifications().unwrap();
    assert!(
        r.deliver_communication_notification(id, &mut center, true, true)
            .unwrap()
    );
    let projected = center.project(false, 1);
    let notice = projected.entries[0].as_ref().unwrap();
    assert_eq!(notice.count, 1);
    assert_eq!(
        notice.target,
        Target::Summary {
            origin: gen_app_contract::notifications::Origin::System,
        }
    );
    assert_eq!(
        notice.origin(),
        gen_app_contract::notifications::Origin::System
    );
    assert!(!notice.private && notice.body.is_empty() && !notice.target.valid());
    assert_eq!(
        r.communication(
            &manager,
            gen_app_contract::communication::Command::OpenNotification(notice.target),
        )
        .err(),
        Some(AppError::Invalid),
        "a public summary cannot be reinterpreted as a journal route"
    );
    let authorized = center.project(true, 1);
    let private_notice = authorized.entries[0].as_ref().unwrap();
    let expected_target = Target::Conversation {
        subscription: 1,
        conversation: id.value(),
    };
    assert_eq!(private_notice.target, expected_target);
    assert_eq!(private_notice.origin(), notice.origin());
    assert_eq!(
        center.activate(notice.token, 1, false),
        Ok(gen_app_contract::notifications::Activation::Authenticate(
            expected_target
        ))
    );
    let notice_token = notice.token;
    owner
        .begin(&mut r, &manager, &a, &p, 11, 500, || true)
        .unwrap();
    respond(&peer, RECEIVE);
    for now in 12..20 {
        if owner
            .progress(&mut r, &manager, &a, &p, now, || true)
            .unwrap()
            == State::Received
        {
            break;
        }
    }
    assert_eq!(owner.state(), mms::stream::State::Received);
    assert_eq!(peer.0.borrow().starts.len(), 1, "no automatic ACK");
    let detail = r.read_mms_detail(&manager, id).unwrap();
    assert_eq!(detail.state, State::Received);
    let revision = detail.revision;
    let projected = r
        .communication(
            &manager,
            gen_app_contract::communication::Command::OpenNotification(Target::Conversation {
                subscription: 1,
                conversation: id.value(),
            }),
        )
        .unwrap();
    let mms = projected.mms.as_ref().unwrap();
    assert_eq!(mms.id.value, id.value());
    assert_eq!(
        mms.state,
        gen_app_contract::communication::HistoryState::Received
    );
    assert!(!mms.can_retrieve);
    let history_id = mms.id;
    let projected = r
        .communication(
            &manager,
            gen_app_contract::communication::Command::ReadMmsPart {
                id: history_id,
                revision,
                part: 0,
                offset: 0,
            },
        )
        .unwrap();
    assert_eq!(
        projected
            .mms
            .as_ref()
            .unwrap()
            .preview
            .as_ref()
            .unwrap()
            .text
            .as_str(),
        "hi"
    );
    let summary = detail.content.unwrap();
    let part = summary.parts[0].as_ref().unwrap();
    assert_eq!(part.media_type.as_str(), "text/plain");
    assert_eq!(part.length, 2);
    let mut data = [0xa5; 8];
    assert_eq!(
        r.read_mms_part(&manager, id, revision, 0, 0, &mut data)
            .unwrap(),
        2
    );
    assert_eq!(&data[..2], b"hi");
    assert_eq!(&data[2..], &[0; 6]);
    assert_eq!(
        r.read_mms_part(&manager, id, revision - 1, 0, 0, &mut data),
        Err(AppError::StaleInstance)
    );
    assert_eq!(data, [0; 8]);
    assert_eq!(
        r.read_mms_part(&manager, id, revision, 0, 3, &mut data),
        Err(AppError::Invalid)
    );
    r.set_kill(&mut manager, Resource::MessagesRead, true, 21)
        .unwrap();
    assert_eq!(
        r.communication(
            &manager,
            gen_app_contract::communication::Command::ReadMmsPart {
                id: history_id,
                revision,
                part: 0,
                offset: 0
            }
        )
        .err(),
        Some(AppError::Denied)
    );
    data.fill(0xa5);
    assert_eq!(
        r.read_mms_part(&manager, id, revision, 0, 0, &mut data),
        Err(AppError::Denied)
    );
    assert_eq!(data, [0; 8]);
    r.set_kill(&mut manager, Resource::MessagesRead, false, 22)
        .unwrap();
    assert!(
        !r.deliver_communication_notification(id, &mut center, true, true)
            .unwrap()
    );
    let projected = center.project(false, 2);
    let notice = projected.entries[0].as_ref().unwrap();
    assert_eq!(notice.count, 1);
    assert_eq!(notice.token.id, notice_token.id);
    assert_eq!(notice.token.revision, notice_token.revision);
    assert_eq!(notice.token.security_epoch, 2);
    owner
        .acknowledge(&mut r, &manager, &a, &p, false, 23, 500, || true)
        .unwrap();
    respond(&peer, &[]);
    for now in 24..30 {
        owner
            .progress(&mut r, &manager, &a, &p, now, || true)
            .unwrap();
        if owner.state() == mms::stream::State::Complete {
            break;
        }
    }
    assert_eq!(owner.state(), mms::stream::State::Complete);
    drop(owner);
    let (mut r, manager) = mount(r.into_device());
    let reloaded = r.load_notifications().unwrap();
    let authenticated = reloaded.project(true, 3);
    let restored = authenticated.entries[0].as_ref().unwrap();
    assert_eq!(restored.target, expected_target);
    assert_eq!(
        restored.origin(),
        gen_app_contract::notifications::Origin::System
    );
    assert_eq!(restored.token.id, notice_token.id);
    assert_eq!(
        reloaded.activate(notice_token, 3, true),
        Err(AppError::StaleInstance)
    );
    assert_eq!(
        reloaded.activate(restored.token, 3, true),
        Ok(gen_app_contract::notifications::Activation::Open(
            expected_target
        ))
    );
    let peer = Peer::default();
    let owner = bridge::Journaled::restore(peer.clone(), &mut r, &manager, id).unwrap();
    assert!(peer.0.borrow().starts.is_empty());
    let detail = r.read_mms_detail(&manager, id).unwrap();
    assert_eq!(
        r.read_mms_part(&manager, id, detail.revision, 0, 1, &mut data)
            .unwrap(),
        1
    );
    assert_eq!(data[0], b'i');
    drop(owner);
}

#[test]
fn journal_failure_cannot_ack_and_recovery_does_not_download_again() {
    let (mut r, manager, fail) = fixture();
    let a = admission();
    let p = profile(&a);
    let peer = Peer::default();
    let op = operation(&mut r);
    let n = mms::decode(NOTIFICATION).unwrap();
    let mut service = mms::stream::Service::incoming(
        peer.clone(),
        &mut r.private_blob_store(),
        op,
        &a,
        &p,
        &n,
        mms::RetrievalMode::Immediate,
        1,
    )
    .unwrap();
    let id = r
        .save_mms_notification(
            &manager,
            op,
            OutgoingContext {
                subscription: 1,
                stable_sim: [1; 32],
                modem_identity: [2; 32],
                at: 1,
            },
            NOTIFICATION,
        )
        .unwrap();
    let mut center = r.load_notifications().unwrap();
    assert!(
        !r.deliver_communication_notification(id, &mut center, false, true)
            .unwrap()
    );
    assert!(center.project(false, 1).entries.iter().all(Option::is_none));
    service
        .begin(&mut r.private_blob_store(), &a, &p, 2, 100)
        .unwrap();
    r.synchronize_mms(&manager, id).unwrap();
    respond(&peer, RECEIVE);
    for now in 3..8 {
        if service
            .progress(&mut r.private_blob_store(), &a, &p, now)
            .unwrap()
            == mms::stream::State::Received
        {
            break;
        }
    }
    fail.set(true);
    assert!(r.synchronize_mms(&manager, id).is_err());
    assert_eq!(peer.0.borrow().starts.len(), 1);
    drop(service);
    fail.set(false);
    let (mut r, manager) = mount(r.into_device());
    let peer = Peer::default();
    let mut owner = bridge::Journaled::restore(peer.clone(), &mut r, &manager, id).unwrap();
    assert!(peer.0.borrow().starts.is_empty());
    assert_eq!(
        r.read_mms_detail(&manager, id).unwrap().state,
        State::Received
    );
    assert!(
        owner
            .acknowledge(&mut r, &manager, &a, &p, false, 10, 100, || false)
            .is_err()
    );
    assert!(peer.0.borrow().starts.is_empty());
    owner
        .acknowledge(&mut r, &manager, &a, &p, false, 11, 100, || true)
        .unwrap();
    assert_eq!(peer.0.borrow().starts.len(), 1);
}

#[test]
fn outgoing_submission_keeps_original_parts_and_uncertain_upload_never_replays() {
    let (mut r, manager, _) = fixture();
    let a = admission();
    let p = profile(&a);
    let peer = Peer::default();
    let upload = blob(&mut r, SEND);
    let op = operation(&mut r);
    let mut owner = bridge::Journaled::outgoing(
        peer.clone(),
        &mut r,
        &manager,
        op,
        &a,
        &p,
        upload,
        1,
        || true,
    )
    .unwrap();
    let id = owner.id();
    assert!(peer.0.borrow().starts.is_empty());
    owner
        .begin(&mut r, &manager, &a, &p, 2, 100, || true)
        .unwrap();
    respond(&peer, CONFIRM);
    for now in 3..10 {
        if owner
            .progress(&mut r, &manager, &a, &p, now, || true)
            .unwrap()
            == State::Submitted
        {
            break;
        }
    }
    assert_eq!(
        r.read_mms_detail(&manager, id).unwrap().state,
        State::Submitted
    );
    let detail = r.read_mms_detail(&manager, id).unwrap();
    let mut bytes = [0; 8];
    assert_eq!(
        r.read_mms_part(&manager, id, detail.revision, 0, 0, &mut bytes)
            .unwrap(),
        2
    );
    assert_eq!(&bytes[..2], b"hi");
    drop(owner);
    let upload = blob(&mut r, SEND);
    let op = operation(&mut r);
    let peer = Peer::default();
    let mut owner = bridge::Journaled::outgoing(
        peer.clone(),
        &mut r,
        &manager,
        op,
        &a,
        &p,
        upload,
        11,
        || true,
    )
    .unwrap();
    let uncertain = owner.id();
    owner
        .begin(&mut r, &manager, &a, &p, 12, 100, || true)
        .unwrap();
    drop(owner);
    let (mut r, manager) = mount(r.into_device());
    let peer = Peer::default();
    let mut recovered =
        bridge::Journaled::restore(peer.clone(), &mut r, &manager, uncertain).unwrap();
    assert_eq!(recovered.state(), mms::stream::State::Unknown);
    assert_eq!(
        r.read_mms_detail(&manager, uncertain).unwrap().state,
        State::Unknown
    );
    assert!(peer.0.borrow().starts.is_empty());
    assert!(
        recovered
            .begin(&mut r, &manager, &a, &p, 1, 100, || true)
            .is_err()
    );
    assert!(peer.0.borrow().starts.is_empty());
    recovered.revoke(&mut r, &manager).unwrap();
}

#[path = "../../../kernel/src/service/connectivity/mms.rs"]
mod wap_worker;
#[derive(Default)]
struct AtWire {
    rx: VecDeque<u8>,
    tx: Vec<u8>,
}
#[derive(Clone, Default)]
struct AtPeer(Rc<RefCell<AtWire>>);
impl modem::Transport for AtPeer {
    fn quiesce(&mut self) -> Result<(), Error> {
        self.0.borrow_mut().rx.clear();
        Ok(())
    }
    fn try_write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        self.0.borrow_mut().tx.extend(bytes);
        Ok(bytes.len())
    }
    fn try_read(&mut self, out: &mut [u8]) -> Result<usize, Error> {
        let mut w = self.0.borrow_mut();
        let n = out.len().min(w.rx.len());
        for b in &mut out[..n] {
            *b = w.rx.pop_front().unwrap();
        }
        Ok(n)
    }
}
impl AtPeer {
    fn feed(&self, b: &[u8]) {
        self.0.borrow_mut().rx.extend(b);
    }
    fn tx(&self) -> Vec<u8> {
        std::mem::take(&mut self.0.borrow_mut().tx)
    }
}
struct WapAuthority {
    live: Cell<bool>,
}
impl wap_worker::Authority for WapAuthority {
    fn current(&self) -> bool {
        self.live.get()
    }
    fn first_unlock_done(&self) -> bool {
        true
    }
    fn unlocked(&self) -> bool {
        self.live.get()
    }
    fn allowed(&self) -> bool {
        self.live.get()
    }
    fn modem_epoch(&self) -> u64 {
        1
    }
}
fn at_backend() -> (modem::AtBackend<AtPeer>, AtPeer) {
    let p = AtPeer::default();
    let mut b = modem::AtBackend::new(p.clone(), SubscriptionId::from_raw(1).unwrap(), 1).unwrap();
    b.set_subscription_identity(SubscriptionIdentity {
        stable_sim: [1; 32],
        modem_identity: [2; 32],
    })
    .unwrap();
    (b, p)
}
fn at_drain(b: &mut modem::AtBackend<AtPeer>) {
    for _ in 0..32 {
        assert!(b.poll().is_none());
    }
}
fn wap_tpdu(reference: u8, total: u8, part: u8, body: &[u8]) -> Vec<u8> {
    let mut raw = [0; 176];
    let n = sms::decode_hex(b"400A912143658709000462115121436500", &mut raw).unwrap();
    let mut raw = raw[..n].to_vec();
    if total == 1 {
        raw.push((7 + body.len()) as u8);
        raw.extend([6, 5, 4, 11, 132, 35, 240]);
    } else {
        raw.push((12 + body.len()) as u8);
        raw.extend([11, 5, 4, 11, 132, 35, 240, 0, 3, reference, total, part]);
    }
    raw.extend(body);
    raw
}
fn at_receive(b: &mut modem::AtBackend<AtPeer>, p: &AtPeer, index: u16, raw: &[u8]) {
    p.feed(format!("+CMTI: \"SM\",{index}\r\n").as_bytes());
    at_drain(b);
    assert_eq!(p.tx(), b"AT+CMGF=0\r");
    p.feed(b"OK\r\n");
    at_drain(b);
    assert_eq!(p.tx(), b"AT+CPMS=\"SM\"\r");
    p.feed(b"OK\r\n");
    at_drain(b);
    assert_eq!(p.tx(), format!("AT+CMGR={index}\r").as_bytes());
    let hex: String = raw.iter().map(|b| format!("{b:02X}")).collect();
    p.feed(format!("+CMGR: 0,,{}\r\n00{hex}\r\nOK\r\n", raw.len()).as_bytes());
    at_drain(b);
    assert!(p.tx().is_empty());
}
fn worker_steps(
    w: &mut wap_worker::WapWorker,
    r: &mut Runtime<Disk>,
    b: &mut modem::AtBackend<AtPeer>,
    a: &WapAuthority,
    now: &mut u64,
    n: usize,
) {
    for _ in 0..n {
        *now += 10_000;
        w.poll(r, b, a, *now);
    }
}
fn finish_delete(b: &mut modem::AtBackend<AtPeer>, p: &AtPeer, index: u16) {
    at_drain(b);
    assert_eq!(p.tx(), b"AT+CPMS=\"SM\"\r", "delete index {index}");
    p.feed(b"OK\r\n");
    at_drain(b);
    assert_eq!(p.tx(), format!("AT+CMGD={index}\r").as_bytes());
    p.feed(b"OK\r\n");
    at_drain(b);
    assert!(p.tx().is_empty());
}
#[test]
fn wap_fragments_survive_restart_before_modem_ack_and_publish_without_a_route() {
    let (mut r, _, _) = fixture();
    let (mut b, p) = at_backend();
    let a = WapAuthority {
        live: Cell::new(true),
    };
    let mut now = 0;
    let mut worker = wap_worker::WapWorker::new();
    worker.unlock();
    worker_steps(&mut worker, &mut r, &mut b, &a, &mut now, 3);
    assert_eq!(worker.next_deadline(), None);
    let mut push = vec![42, 6, 3, 0xbe, 0xaf, 0x84];
    push.extend(NOTIFICATION);
    let split = 20;
    let first = wap_tpdu(7, 2, 1, &push[..split]);
    let second = wap_tpdu(7, 2, 2, &push[split..]);
    at_receive(&mut b, &p, 1, &first);
    // One service step persists the first fragment; no modem deletion yet.
    worker_steps(&mut worker, &mut r, &mut b, &a, &mut now, 1);
    at_drain(&mut b);
    assert!(p.tx().is_empty());
    assert!(r.read_communication_page(None).unwrap().records.is_empty());
    // Crash before modem ACK: the exact stored fragment remains recoverable.
    let (mut r, mut manager) = mount(r.into_device());
    let (mut b, p) = at_backend();
    let mut worker = wap_worker::WapWorker::new();
    worker_steps(&mut worker, &mut r, &mut b, &a, &mut now, 3);
    at_receive(&mut b, &p, 1, &first);
    worker_steps(&mut worker, &mut r, &mut b, &a, &mut now, 3);
    finish_delete(&mut b, &p, 1);
    at_receive(&mut b, &p, 2, &second);
    worker_steps(&mut worker, &mut r, &mut b, &a, &mut now, 1);
    at_drain(&mut b);
    assert!(p.tx().is_empty());
    // Complete groups promote one real journal entry before the final ACK.
    worker_steps(&mut worker, &mut r, &mut b, &a, &mut now, 1);
    at_drain(&mut b);
    assert!(p.tx().is_empty());
    let records = r.read_communication_page(None).unwrap().records;
    assert_eq!(records.len(), 1);
    let id = records[0].id;
    assert_eq!(worker.take_notification(), Some(id));
    assert_eq!(worker.take_notification(), None);
    assert_eq!(
        records[0].kind,
        gen_runtime::communication_store::Kind::IncomingMms
    );
    assert_eq!(records[0].state, State::PendingDownload);
    assert_eq!(
        r.load_mms_notification(&manager, id).unwrap().as_slice(),
        NOTIFICATION
    );
    assert_eq!(
        r.read_mms_detail(&manager, id).unwrap().state,
        State::PendingDownload
    );
    assert!(r.load_mms_record(&manager, id).is_err()); // no invented carrier/HTTP transaction
    worker_steps(&mut worker, &mut r, &mut b, &a, &mut now, 3);
    finish_delete(&mut b, &p, 2);
    // Delivery replay after restart is deduplicated by authenticated SIM+notification.
    let one = wap_tpdu(8, 1, 1, &push);
    at_receive(&mut b, &p, 3, &one);
    worker_steps(&mut worker, &mut r, &mut b, &a, &mut now, 5);
    finish_delete(&mut b, &p, 3);
    let records = r.read_communication_page(None).unwrap().records;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].id, id);
    // Revocation before commit neither deletes the modem entry nor leaks a receipt.
    at_receive(&mut b, &p, 4, &first);
    a.live.set(false);
    worker.poll(&mut r, &mut b, &a, now);
    assert_eq!(worker.take_notification(), None);
    at_drain(&mut b);
    assert!(p.tx().is_empty());
    assert!(b.poll_wap_push().is_none());
    r.lock(&mut manager, now).unwrap();
    assert!(r.load_mms_notification(&manager, id).is_err());
}

#[test]
fn wap_conflicting_fragments_and_cross_sim_never_form_a_message() {
    use gen_runtime::wap_push_store::WapScan;
    let (mut r, _, _) = fixture();
    fn context(sim: u8) -> OutgoingContext {
        OutgoingContext {
            subscription: sim as u64,
            stable_sim: [sim; 32],
            modem_identity: [2; 32],
            at: 1,
        }
    }
    fn put(
        r: &mut Runtime<Disk>,
        sim: u8,
        raw: &[u8],
    ) -> Result<gen_runtime::wap_push_store::WapCommit, AppError> {
        let mut s = WapScan::default();
        while !r.scan_wap_fragment(&mut s, &context(sim), raw)? {}
        r.commit_wap_fragment(s, context(sim), raw)
    }
    let first = wap_tpdu(1, 2, 1, b"first");
    let other = wap_tpdu(1, 2, 2, b"second");
    let left = put(&mut r, 1, &first).unwrap();
    assert!(!left.complete);
    let right = put(&mut r, 2, &other).unwrap();
    assert_ne!(left.operation, right.operation);
    assert!(!right.complete);
    assert_eq!(put(&mut r, 1, &first).unwrap().operation, left.operation);
    let conflict = wap_tpdu(1, 2, 1, b"changed");
    assert_eq!(put(&mut r, 1, &conflict).err(), Some(AppError::Invalid));
    assert_eq!(put(&mut r, 1, &other).err(), Some(AppError::Invalid));
    assert!(r.promote_wap_group(left.operation).is_err());
    put(&mut r, 1, &wap_tpdu(2, 2, 1, b"third")).unwrap();
    put(&mut r, 1, &wap_tpdu(3, 2, 1, b"fourth")).unwrap();
    assert_eq!(
        put(&mut r, 1, &wap_tpdu(4, 2, 1, b"fifth")).err(),
        Some(AppError::Capacity)
    );
    assert!(r.read_communication_page(None).unwrap().records.is_empty());
}

#[test]
fn wap_storage_failure_never_acknowledges_or_publishes_an_uncommitted_fragment() {
    let (mut r, _, fail) = fixture();
    let (mut backend, peer) = at_backend();
    let authority = WapAuthority {
        live: Cell::new(true),
    };
    let mut now = 0;
    let mut worker = wap_worker::WapWorker::new();
    worker_steps(&mut worker, &mut r, &mut backend, &authority, &mut now, 3);
    let fragment = wap_tpdu(7, 2, 1, b"pending");
    at_receive(&mut backend, &peer, 5, &fragment);
    fail.set(true);
    worker_steps(&mut worker, &mut r, &mut backend, &authority, &mut now, 1);
    at_drain(&mut backend);
    assert!(
        peer.tx().is_empty(),
        "CMGD is forbidden before a durable commit"
    );
    assert_eq!(worker.take_notification(), None);
    fail.set(false);
    let (mut restored, _) = mount(r.into_device());
    assert!(
        restored
            .read_communication_page(None)
            .unwrap()
            .records
            .is_empty()
    );
    assert!(
        restored
            .wap_groups_page(None)
            .unwrap()
            .0
            .into_iter()
            .flatten()
            .all(|g| !g.complete)
    );
}
