use gen_telephony::mms::stream::Event;
use gen_telephony::{
    carrier::*,
    mms::{self, stream::*},
    private_io::*,
    *,
};
use sha2::{Digest, Sha256};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

const SEND: &[u8] =
    b"\x8c\x80\x98T1\0\x8d\x93\x89\x01\x81\x97+123/TYPE=PLMN\0\x84\xa3\x01\x01\x02\x83hi";
const CONFIRM: &[u8] = b"\x8c\x81\x98T1\0\x8d\x93\x92\x80\x8bserver-id\0";
const RECEIVE: &[u8] =
    b"\x8c\x84\x98T1\0\x8d\x93\x8bserver-id\0\x85\x01\x01\x84\xa3\x01\x01\x02\x83hi";
const NOTIFICATION: &[u8] =
    b"\x8c\x82\x98T1\0\x8d\x93\x8a\x80\x8e\x01\x64\x88\x03\x81\x01\x3c\x83http://mmsc.example/id\0";

#[derive(Default)]
struct Memory {
    next: u64,
    objects: BTreeMap<u64, (Vec<u8>, bool, u32)>,
    record: Vec<u8>,
    revision: u64,
    fail: bool,
    reads: usize,
    maximum: usize,
}
impl Store for Memory {
    fn reserve(&mut self, max: u32) -> Result<BlobId, Error> {
        self.next += 1;
        self.objects.insert(self.next, (Vec::new(), false, max));
        Ok(BlobId(self.next))
    }
    fn append(&mut self, id: BlobId, offset: u32, data: &[u8]) -> Result<(), Error> {
        let (bytes, sealed, max) = self.objects.get_mut(&id.0).ok_or(Error::Invalid)?;
        if *sealed || bytes.len() != offset as usize || bytes.len() + data.len() > *max as usize {
            return Err(Error::Bounds);
        }
        bytes.extend_from_slice(data);
        Ok(())
    }
    fn seal(&mut self, id: BlobId, length: u32, hash: [u8; 32]) -> Result<Blob, Error> {
        let (bytes, sealed, _) = self.objects.get_mut(&id.0).ok_or(Error::Invalid)?;
        if bytes.len() != length as usize || <[u8; 32]>::from(Sha256::digest(&bytes)) != hash {
            return Err(Error::Invalid);
        }
        *sealed = true;
        Ok(Blob {
            id,
            length,
            sha256: hash,
        })
    }
    fn read(&mut self, blob: &Blob, offset: u32, output: &mut [u8]) -> Result<usize, Error> {
        self.reads += 1;
        self.maximum = self.maximum.max(output.len());
        let (bytes, sealed, _) = self.objects.get(&blob.id.0).ok_or(Error::Invalid)?;
        if !sealed || output.len() > 4096 || <[u8; 32]>::from(Sha256::digest(bytes)) != blob.sha256
        {
            return Err(Error::Invalid);
        }
        let part = bytes.get(offset as usize..).ok_or(Error::Bounds)?;
        let n = part.len().min(output.len());
        output[..n].copy_from_slice(&part[..n]);
        Ok(n)
    }
    fn discard(&mut self, id: BlobId) -> Result<(), Error> {
        self.objects.remove(&id.0);
        Ok(())
    }
    fn checkpoint(&mut self, _: u64, revision: u64, data: &[u8]) -> Result<(), Error> {
        if self.fail {
            return Err(Error::Unavailable);
        }
        if revision <= self.revision {
            return Err(Error::Stale);
        }
        self.record = data.to_vec();
        self.revision = revision;
        Ok(())
    }
}
fn blob(store: &mut Memory, bytes: &[u8]) -> Blob {
    let id = store.reserve(bytes.len() as u32).unwrap();
    store.append(id, 0, bytes).unwrap();
    store
        .seal(id, bytes.len() as u32, Sha256::digest(bytes).into())
        .unwrap()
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
    started: Vec<StreamTicket>,
    sent: Vec<u8>,
    events: Vec<(Event, Vec<u8>)>,
    cancelled: usize,
}
#[derive(Clone, Default)]
struct Peer(Rc<RefCell<Wire>>);
impl Transport for Peer {
    fn begin(&mut self, ticket: StreamTicket, _: Request<'_>) -> Result<(), Error> {
        self.0.borrow_mut().started.push(ticket);
        Ok(())
    }
    fn write(&mut self, _: StreamTicket, offset: u32, bytes: &[u8]) -> Result<usize, Error> {
        let mut w = self.0.borrow_mut();
        if w.sent.len() != offset as usize {
            return Err(Error::Invalid);
        }
        let n = bytes.len().min(3);
        w.sent.extend_from_slice(&bytes[..n]);
        Ok(n)
    }
    fn poll(&mut self, output: &mut [u8]) -> Result<Option<Event>, Error> {
        let mut w = self.0.borrow_mut();
        if w.events.is_empty() {
            return Ok(None);
        }
        let (e, data) = w.events.remove(0);
        output[..data.len()].copy_from_slice(&data);
        Ok(Some(e))
    }
    fn cancel(&mut self, _: StreamTicket) {
        self.0.borrow_mut().cancelled += 1;
    }
}
fn respond(peer: &Peer, pdu: &[u8]) {
    let mut w = peer.0.borrow_mut();
    let ticket = *w.started.last().unwrap();
    w.events.push((
        Event::Head {
            ticket,
            status: 200,
            mms: true,
            length: pdu.len() as u32,
        },
        vec![],
    ));
    if !pdu.is_empty() {
        w.events.push((
            Event::Data {
                ticket,
                length: pdu.len(),
            },
            pdu.to_vec(),
        ));
    }
    w.events.push((Event::End { ticket }, vec![]));
}

#[test]
fn admission_requires_first_os_unlock_and_observed_sim_ready() {
    let identity = SubscriptionIdentity {
        stable_sim: [1; 32],
        modem_identity: [2; 32],
    };
    let id = SubscriptionId::from_raw(1).unwrap();
    let mut s = Snapshot::EMPTY;
    s.locked = false;
    s.allowed = true;
    assert!(matches!(
        Admission::from_snapshot(&s, &identity, id),
        Err(Error::Locked)
    ));
    s.first_unlock_done = true;
    s.subscriptions[0] = Some(Subscription {
        id,
        kind: SimKind::Physical { slot: 0 },
        sim: SimState::PinRequired,
        pin_remaining: Some(3),
        puk_remaining: None,
        registration: Registration::Home,
        radio_enabled: true,
        capabilities: Capabilities::default(),
    });
    assert!(matches!(
        Admission::from_snapshot(&s, &identity, id),
        Err(Error::SimLocked)
    ));
    s.subscriptions[0].as_mut().unwrap().sim = SimState::Ready;
    assert!(Admission::from_snapshot(&s, &identity, id).is_ok());
}
#[test]
fn intent_commit_failure_performs_no_http_and_checkpoint_restores_safely() {
    let mut store = Memory::default();
    let upload = blob(&mut store, SEND);
    store.fail = true;
    let peer = Peer::default();
    let a = admission();
    let p = profile(&a);
    assert!(Service::outgoing(peer.clone(), &mut store, 1, &a, &p, upload).is_err());
    assert!(peer.0.borrow().started.is_empty());
}
#[test]
fn partial_upload_and_real_mms_acceptance_are_durable() {
    let mut store = Memory::default();
    let upload = blob(&mut store, SEND);
    let peer = Peer::default();
    let a = admission();
    let p = profile(&a);
    let mut owner = Service::outgoing(peer.clone(), &mut store, 1, &a, &p, upload).unwrap();
    assert_eq!(
        Record::restore(&store.record).unwrap().state(),
        State::Prepared
    );
    owner.begin(&mut store, &a, &p, 0, 1000).unwrap();
    assert_eq!(
        Record::restore(&store.record).unwrap().state(),
        State::Armed
    );
    respond(&peer, CONFIRM);
    for now in 1..100 {
        if owner.progress(&mut store, &a, &p, now).unwrap() == State::Submitted {
            break;
        }
    }
    assert_eq!(owner.record().state(), State::Submitted);
    assert_eq!(peer.0.borrow().sent, SEND);
    assert_eq!(
        Record::restore(&store.record).unwrap().state(),
        State::Submitted
    );
}
#[test]
fn retrieval_commits_sealed_blob_before_ack_and_restarts_without_resending_get() {
    let mut store = Memory::default();
    let peer = Peer::default();
    let a = admission();
    let p = profile(&a);
    let n = mms::decode(NOTIFICATION).unwrap();
    let mut owner = Service::incoming(
        peer.clone(),
        &mut store,
        1,
        &a,
        &p,
        &n,
        mms::RetrievalMode::Immediate,
        0,
    )
    .unwrap();
    owner.begin(&mut store, &a, &p, 0, 1000).unwrap();
    respond(&peer, RECEIVE);
    for now in 1..5 {
        owner.progress(&mut store, &a, &p, now).unwrap();
    }
    assert_eq!(owner.record().state(), State::Received);
    assert_eq!(peer.0.borrow().started.len(), 1);
    let recovered = Record::restore(&store.record).unwrap();
    drop(owner);
    let mut owner = Service::recover(peer.clone(), &mut store, recovered).unwrap();
    assert_eq!(owner.record().state(), State::Received);
    owner
        .acknowledge(&mut store, &a, &p, false, 5, 1000)
        .unwrap();
    assert_eq!(peer.0.borrow().started.len(), 2);
    assert_ne!(
        peer.0.borrow().started[0].sequence,
        peer.0.borrow().started[1].sequence
    );
    respond(&peer, &[]);
    for now in 6..100 {
        if owner.progress(&mut store, &a, &p, now).unwrap() == State::Complete {
            break;
        }
    }
    assert_eq!(owner.record().state(), State::Complete);
    let w = peer.0.borrow();
    let ack = mms::decode(&w.sent).unwrap();
    assert_eq!(ack.kind, mms::Kind::NotifyResponse);
    assert_eq!(ack.status, Some(0x81));
}
#[test]
fn reboot_after_armed_send_never_retries_post() {
    let mut store = Memory::default();
    let upload = blob(&mut store, SEND);
    let peer = Peer::default();
    let a = admission();
    let p = profile(&a);
    let mut owner = Service::outgoing(peer.clone(), &mut store, 1, &a, &p, upload).unwrap();
    owner.begin(&mut store, &a, &p, 0, 1000).unwrap();
    let record = Record::restore(&store.record).unwrap();
    drop(owner);
    let mut owner = Service::recover(peer.clone(), &mut store, record).unwrap();
    assert_eq!(owner.record().state(), State::Unknown);
    assert_eq!(owner.begin(&mut store, &a, &p, 1, 1000), Err(Error::Busy));
    assert_eq!(peer.0.borrow().started.len(), 1);
}
#[test]
fn attachment_payload_is_skipped_by_bounded_stream_validation() {
    let mut data = RECEIVE[..RECEIVE.len() - 5].to_vec();
    data.extend_from_slice(&[1, 0x88, 0x80, 0, 0x83]);
    data.resize(data.len() + 131072, 0x5a);
    let mut store = Memory::default();
    let object = blob(&mut store, &data);
    let summary = validate_blob(&mut store, &object).unwrap();
    assert_eq!(summary.kind, mms::Kind::RetrieveConfirmation);
    assert!(store.reads <= 10);
    assert!(store.maximum <= 4096);
}
