use gen_telephony::{
    Capabilities, Error, Registration, SimKind, SimState, Snapshot, Subscription, SubscriptionId,
    SubscriptionIdentity,
    carrier::Admission,
    esim::{
        es10::{self, Iccid, Management},
        lpa::*,
    },
    private_io::*,
};
use sha2::{Digest, Sha256};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

#[derive(Default)]
struct Disk {
    next: u64,
    objects: BTreeMap<u64, Vec<u8>>,
    record: Vec<u8>,
    revision: u64,
    fail: bool,
}
impl Store for Disk {
    fn reserve(&mut self, _: u32) -> Result<BlobId, Error> {
        self.next += 1;
        self.objects.insert(self.next, Vec::new());
        Ok(BlobId(self.next))
    }
    fn append(&mut self, id: BlobId, offset: u32, data: &[u8]) -> Result<(), Error> {
        let bytes = self.objects.get_mut(&id.0).ok_or(Error::Invalid)?;
        if bytes.len() != offset as usize {
            return Err(Error::Bounds);
        }
        bytes.extend_from_slice(data);
        Ok(())
    }
    fn seal(&mut self, id: BlobId, length: u32, hash: [u8; 32]) -> Result<Blob, Error> {
        let bytes = self.objects.get(&id.0).ok_or(Error::Invalid)?;
        if bytes.len() != length as usize || <[u8; 32]>::from(Sha256::digest(bytes)) != hash {
            return Err(Error::Invalid);
        }
        Ok(Blob {
            id,
            length,
            sha256: hash,
        })
    }
    fn read(&mut self, blob: &Blob, offset: u32, out: &mut [u8]) -> Result<usize, Error> {
        let bytes = self.objects.get(&blob.id.0).ok_or(Error::Invalid)?;
        if <[u8; 32]>::from(Sha256::digest(bytes)) != blob.sha256 {
            return Err(Error::Invalid);
        }
        let bytes = bytes.get(offset as usize..).ok_or(Error::Bounds)?;
        let n = bytes.len().min(out.len());
        out[..n].copy_from_slice(&bytes[..n]);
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
        self.revision = revision;
        self.record = data.to_vec();
        Ok(())
    }
}
fn admission() -> Admission {
    let mut s = Snapshot::EMPTY;
    s.first_unlock_done = true;
    s.locked = false;
    s.allowed = true;
    s.modem_epoch = 2;
    let id = SubscriptionId::from_raw(1).unwrap();
    s.subscriptions[0] = Some(Subscription {
        id,
        kind: SimKind::Esim { slot: 0, port: 0 },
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
        id,
    )
    .unwrap()
}
#[derive(Default)]
struct Card {
    commands: Vec<Vec<u8>>,
    replies: Vec<(Reply, Vec<u8>)>,
    cancelled: Vec<Ticket>,
    eid: [u8; 16],
    bare_ok: bool,
    split: bool,
    observed: Option<bool>,
    remaining: Vec<u8>,
}
#[derive(Clone, Default)]
struct Peer(Rc<RefCell<Card>>);
impl ApduTransport for Peer {
    fn begin(
        &mut self,
        ticket: Ticket,
        command: &gen_telephony::uicc::Apdu,
        _: u64,
    ) -> Result<(), Error> {
        let mut card = self.0.borrow_mut();
        let cmd = command.as_bytes();
        card.commands.push(cmd.to_vec());
        let data = if cmd[1] == 0xa4 {
            vec![0x90, 0]
        } else if cmd[1] == 0xc0 {
            core::mem::take(&mut card.remaining)
        } else if cmd.get(5..11) == Some(&[0xbf, 0x3e, 3, 0x5c, 1, 0x5a]) {
            let mut v = vec![0xbf, 0x3e, 18, 0x5a, 16];
            v.extend_from_slice(&card.eid);
            v.extend_from_slice(&[0x90, 0]);
            if card.split {
                card.remaining = v.split_off(8);
                v.extend_from_slice(&[0x61, (card.remaining.len() - 2) as u8]);
            }
            v
        } else if cmd.get(5..7) == Some(&[0xbf, 0x2d]) {
            let mut v = if let Some(state) = card.observed {
                let mut v = vec![0xbf, 0x2d, 20, 0xa0, 18, 0xe3, 16, 0x5a, 10];
                v.extend_from_slice(&[0x98, 0x10, 0x32, 0x54, 0x76, 0x98, 0x10, 0x32, 0x54, 0xf6]);
                v.extend_from_slice(&[0x9f, 0x70, 1, u8::from(state)]);
                v
            } else {
                vec![0xbf, 0x2d, 2, 0xa0, 0]
            };
            v.extend_from_slice(&[0x90, 0]);
            v
        } else if card.bare_ok {
            vec![0x90, 0]
        } else {
            vec![0xbf, cmd[6], 3, 0x80, 1, 0, 0x90, 0]
        };
        let length = data.len();
        card.replies.push((Reply { ticket, length }, data));
        Ok(())
    }
    fn poll(&mut self, out: &mut [u8]) -> Result<Option<Reply>, Error> {
        let mut card = self.0.borrow_mut();
        if card.replies.is_empty() {
            return Ok(None);
        }
        let (reply, data) = card.replies.remove(0);
        out[..data.len()].copy_from_slice(&data);
        Ok(Some(reply))
    }
    fn cancel(&mut self, ticket: Ticket) {
        self.0.borrow_mut().cancelled.push(ticket);
    }
}

#[test]
fn uncertain_management_reconciles_by_observation_without_mutation_replay() {
    for (action, observed, expected) in [
        (Management::Enable, Some(true), State::Completed),
        (Management::Disable, Some(true), State::Rejected),
        (Management::Delete, None, State::Completed),
    ] {
        let mut store = Disk::default();
        let peer = Peer::default();
        peer.0.borrow_mut().eid = [0x89; 16];
        peer.0.borrow_mut().observed = observed;
        let a = admission();
        let mut first = Executor::management(
            peer.clone(),
            &mut store,
            1,
            &a,
            [0x89; 16],
            0,
            action,
            &iccid(),
        )
        .unwrap();
        first.begin(&mut store, &a, 0, 100).unwrap();
        drop(first);
        let record = Record::restore(&store.record).unwrap();
        let mut owner = Executor::reconcile(peer.clone(), &mut store, record, &a, 0).unwrap();
        owner.begin(&mut store, &a, 1, 100).unwrap();
        for now in 2..30 {
            if owner.progress(&mut store, &a, now).unwrap() != State::Armed {
                break;
            }
        }
        assert_eq!(owner.record().state(), expected);
        let card = peer.0.borrow();
        assert_eq!(card.commands.len(), 3);
        assert_eq!(&card.commands[2][5..7], &[0xbf, 0x2d]);
        assert!(!card.commands.iter().any(|c| {
            c.get(5..7)
                .is_some_and(|t| t == [0xbf, 0x31] || t == [0xbf, 0x32] || t == [0xbf, 0x33])
        }));
    }
}
fn iccid() -> Iccid {
    Iccid::new([0x98, 0x10, 0x32, 0x54, 0x76, 0x98, 0x10, 0x32, 0x54, 0xf6]).unwrap()
}

#[test]
fn all_management_operations_require_eid_and_durable_result() {
    for action in [Management::Enable, Management::Disable, Management::Delete] {
        let mut store = Disk::default();
        let peer = Peer::default();
        peer.0.borrow_mut().eid = [0x89; 16];
        peer.0.borrow_mut().split = true;
        let a = admission();
        let mut owner = Executor::management(
            peer.clone(),
            &mut store,
            1,
            &a,
            [0x89; 16],
            0,
            action,
            &iccid(),
        )
        .unwrap();
        assert_eq!(
            Record::restore(&store.record).unwrap().state(),
            State::Prepared
        );
        assert!(peer.0.borrow().commands.is_empty());
        owner.begin(&mut store, &a, 0, 100).unwrap();
        for now in 1..20 {
            if owner.progress(&mut store, &a, now).unwrap() == State::Completed {
                break;
            }
        }
        assert_eq!(owner.record().state(), State::Completed);
        assert!(owner.record().result().is_some());
        let record = Record::restore(&store.record).unwrap();
        assert_eq!(record.state(), State::Completed);
        let commands = &peer.0.borrow().commands;
        assert_eq!(commands.len(), 4);
        assert_eq!(commands[0], es10::select(0).unwrap().as_bytes());
        assert_eq!(commands[2][1], 0xc0);
    }
}
#[test]
fn bare_apdu_ok_never_means_profile_installed_or_enabled() {
    let mut store = Disk::default();
    let peer = Peer::default();
    peer.0.borrow_mut().eid = [0x89; 16];
    peer.0.borrow_mut().bare_ok = true;
    let a = admission();
    let mut owner = Executor::management(
        peer,
        &mut store,
        1,
        &a,
        [0x89; 16],
        0,
        Management::Enable,
        &iccid(),
    )
    .unwrap();
    owner.begin(&mut store, &a, 0, 100).unwrap();
    let mut error = None;
    for now in 1..20 {
        if let Err(e) = owner.progress(&mut store, &a, now) {
            error = Some(e);
            break;
        }
    }
    assert!(error.is_some());
    assert_eq!(owner.record().state(), State::Unknown);
    assert!(owner.record().result().is_none());
}
#[test]
fn wrong_card_never_receives_mutating_command() {
    let mut store = Disk::default();
    let peer = Peer::default();
    peer.0.borrow_mut().eid = [0x88; 16];
    let a = admission();
    let mut owner = Executor::management(
        peer.clone(),
        &mut store,
        1,
        &a,
        [0x89; 16],
        0,
        Management::Delete,
        &iccid(),
    )
    .unwrap();
    owner.begin(&mut store, &a, 0, 100).unwrap();
    for now in 1..10 {
        if owner.progress(&mut store, &a, now).is_err() {
            break;
        }
    }
    assert_eq!(peer.0.borrow().commands.len(), 2);
    assert_eq!(owner.record().state(), State::Unknown);
}
#[test]
fn journal_failure_prevents_every_apdu() {
    let mut store = Disk::default();
    let peer = Peer::default();
    let a = admission();
    let mut owner = Executor::management(
        peer.clone(),
        &mut store,
        1,
        &a,
        [0x89; 16],
        0,
        Management::Enable,
        &iccid(),
    )
    .unwrap();
    store.fail = true;
    assert_eq!(owner.begin(&mut store, &a, 0, 100), Err(Error::Unavailable));
    assert!(peer.0.borrow().commands.is_empty());
}
#[test]
fn power_loss_restores_uncertainty_without_replaying_mutation() {
    let mut store = Disk::default();
    let peer = Peer::default();
    let a = admission();
    let mut owner = Executor::management(
        peer.clone(),
        &mut store,
        1,
        &a,
        [0x89; 16],
        0,
        Management::Delete,
        &iccid(),
    )
    .unwrap();
    owner.begin(&mut store, &a, 0, 100).unwrap();
    owner.progress(&mut store, &a, 1).unwrap();
    let record = Record::restore(&store.record).unwrap();
    drop(owner);
    assert_eq!(
        Executor::<Peer>::recover(&mut store, record)
            .unwrap()
            .state(),
        State::Unknown
    );
    assert_eq!(peer.0.borrow().commands.len(), 1);
    assert_eq!(peer.0.borrow().cancelled.len(), 1);
}
#[test]
fn checkpoints_reject_every_truncation_and_unknown_state() {
    let mut store = Disk::default();
    let peer = Peer::default();
    let a = admission();
    let _owner = Executor::management(
        peer,
        &mut store,
        1,
        &a,
        [0x89; 16],
        0,
        Management::Delete,
        &iccid(),
    )
    .unwrap();
    for n in 0..store.record.len() {
        assert!(Record::restore(&store.record[..n]).is_err());
    }
    store.record[20] = 99;
    assert!(Record::restore(&store.record).is_err());
}
