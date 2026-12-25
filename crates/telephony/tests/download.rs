//! Independent scripted ES9/ES10 peers verify wire framing and orchestration.
//! Fixture signatures/certificates are opaque dummy bytes: these tests do not
//! claim PKI verification or operator/eUICC certification.
use gen_telephony::{
    Capabilities, Error, Registration, SimKind, SimState, Snapshot, Subscription, SubscriptionId,
    SubscriptionIdentity,
    carrier::{Admission, Binding, IpFamily, Profile, Role, Roles, RouteChoice},
    esim::{
        ActivationCode,
        download::{self, Download, Operations, Remote, Stage},
        lpa::{ApduTransport, Reply, Ticket},
    },
    private_io::*,
};
use sha2::{Digest, Sha256};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

#[derive(Default)]
struct Disk {
    next: u64,
    objects: BTreeMap<u64, Vec<u8>>,
    records: BTreeMap<u64, (u64, Vec<u8>)>,
    max_live: usize,
    fail: bool,
    fail_operation: Option<u64>,
    next_operation: u64,
}
impl Store for Disk {
    fn reserve_operations<const N: usize>(&mut self) -> Result<[u64; N], Error> {
        if N == 0 || N > 16 || self.records.len() + N > 16 {
            return Err(Error::Exhausted);
        }
        let mut ids = [0; N];
        for id in &mut ids {
            self.next_operation += 1;
            *id = self.next_operation;
            self.records.insert(*id, (0, Vec::new()));
        }
        Ok(ids)
    }
    fn read_checkpoint(&mut self, op: u64, out: &mut [u8]) -> Result<Option<(u64, usize)>, Error> {
        let Some((r, b)) = self.records.get(&op) else {
            return Ok(None);
        };
        if *r == 0 {
            return Ok(None);
        }
        if b.len() > out.len() {
            return Err(Error::Bounds);
        }
        out[..b.len()].copy_from_slice(b);
        Ok(Some((*r, b.len())))
    }
    fn retire_checkpoint(&mut self, op: u64) -> Result<(), Error> {
        self.records.remove(&op);
        Ok(())
    }
    fn reserve(&mut self, max: u32) -> Result<BlobId, Error> {
        if max > 307200 || self.objects.len() == 4 {
            return Err(Error::Bounds);
        }
        self.next += 1;
        self.objects.insert(self.next, Vec::new());
        self.max_live = self.max_live.max(self.objects.len());
        Ok(BlobId(self.next))
    }
    fn append(&mut self, id: BlobId, offset: u32, data: &[u8]) -> Result<(), Error> {
        assert!(data.len() <= 4096);
        let b = self.objects.get_mut(&id.0).ok_or(Error::Invalid)?;
        if b.len() != offset as usize {
            return Err(Error::Invalid);
        }
        b.extend_from_slice(data);
        Ok(())
    }
    fn seal(&mut self, id: BlobId, length: u32, sha256: [u8; 32]) -> Result<Blob, Error> {
        let b = self.objects.get(&id.0).ok_or(Error::Invalid)?;
        if b.len() != length as usize || <[u8; 32]>::from(Sha256::digest(b)) != sha256 {
            return Err(Error::Invalid);
        }
        Ok(Blob { id, length, sha256 })
    }
    fn read(&mut self, blob: &Blob, offset: u32, out: &mut [u8]) -> Result<usize, Error> {
        assert!(out.len() <= 4096);
        let b = self.objects.get(&blob.id.0).ok_or(Error::Invalid)?;
        if b.len() != blob.length as usize || <[u8; 32]>::from(Sha256::digest(b)) != blob.sha256 {
            return Err(Error::Invalid);
        }
        let b = b.get(offset as usize..).ok_or(Error::Bounds)?;
        let n = b.len().min(out.len());
        out[..n].copy_from_slice(&b[..n]);
        Ok(n)
    }
    fn discard(&mut self, id: BlobId) -> Result<(), Error> {
        self.objects.remove(&id.0);
        Ok(())
    }
    fn checkpoint(&mut self, op: u64, rev: u64, data: &[u8]) -> Result<(), Error> {
        if self.fail || self.fail_operation == Some(op) {
            return Err(Error::Unavailable);
        }
        if self.records.get(&op).is_some_and(|(r, _)| *r >= rev) {
            return Err(Error::Stale);
        }
        self.records.insert(op, (rev, data.to_vec()));
        Ok(())
    }
}
fn put<S: Store>(s: &mut S, b: &[u8]) -> Blob {
    let id = s.reserve(b.len() as u32).unwrap();
    for (i, c) in b.chunks(4096).enumerate() {
        s.append(id, (i * 4096) as u32, c).unwrap();
    }
    s.seal(id, b.len() as u32, Sha256::digest(b).into())
        .unwrap()
}
#[derive(Default)]
struct Card {
    commands: Vec<Vec<u8>>,
    reply: Option<(Reply, Vec<u8>)>,
    more: Vec<u8>,
    command: Vec<u8>,
    package: bool,
    mutations: usize,
    cancelled: usize,
    notification: bool,
    sessions: Vec<Option<gen_telephony::carrier::ApduSession>>,
}
#[derive(Clone, Default)]
struct Apdu(Rc<RefCell<Card>>);
impl ApduTransport for Apdu {
    fn begin(
        &mut self,
        ticket: Ticket,
        command: &gen_telephony::uicc::Apdu,
        _: u64,
    ) -> Result<(), Error> {
        let c = command.as_bytes();
        let mut card = self.0.borrow_mut();
        card.commands.push(c.to_vec());
        card.sessions.push(ticket.session);
        let mut answer = if c[1] == 0xa4 {
            Vec::new()
        } else if c[1] == 0xc0 {
            core::mem::take(&mut card.more)
        } else {
            let n = c[4] as usize;
            card.command.extend_from_slice(&c[5..5 + n]);
            if c[2] != 0x91 {
                Vec::new()
            } else {
                let data = core::mem::take(&mut card.command);
                match data.get(..2) {
                    Some([0xbf, 0x3e]) => {
                        let mut b = vec![0xbf, 0x3e, 18, 0x5a, 16];
                        b.extend_from_slice(&[0x89; 16]);
                        b
                    }
                    Some([0xbf, 0x20]) => include_bytes!("fixtures/esim/info.der").to_vec(),
                    Some([0xbf, 0x2e]) => include_bytes!("fixtures/esim/challenge.der").to_vec(),
                    Some([0xbf, 0x38]) => {
                        card.mutations += 1;
                        include_bytes!("fixtures/esim/authenticate.der").to_vec()
                    }
                    Some([0xbf, 0x21]) => {
                        card.mutations += 1;
                        assert!(data.windows(2).any(|v| v == [4, 32]));
                        include_bytes!("fixtures/esim/prepare.der").to_vec()
                    }
                    Some([0xbf, 0x36]) => {
                        card.package = true;
                        Vec::new()
                    }
                    Some([0xbf, 0x30]) => {
                        assert_eq!(data, &[0xbf, 0x30, 3, 0x80, 1, 1]);
                        card.notification = false;
                        vec![0xbf, 0x30, 3, 0x80, 1, 0]
                    }
                    Some([0xbf, 0x28]) => {
                        if card.notification {
                            include_bytes!("fixtures/esim/list.der").to_vec()
                        } else {
                            vec![0xbf, 0x28, 2, 0xa0, 0]
                        }
                    }
                    Some([0xbf, 0x2b]) => {
                        assert_eq!(data, &[0xbf, 0x2b, 5, 0xa0, 3, 0x80, 1, 1]);
                        include_bytes!("fixtures/esim/retrieve.der").to_vec()
                    }
                    Some([0xbf, 0x41]) => {
                        assert_eq!(data, &[0xbf, 0x41, 6, 0x80, 1, 1, 0x81, 1, 0]);
                        include_bytes!("fixtures/esim/cancel.der").to_vec()
                    }
                    Some([0xbf, tag @ 0x31..=0x33]) => {
                        card.mutations += 1;
                        vec![0xbf, *tag, 3, 0x80, 1, 0]
                    }
                    _ if card.package && data.first() == Some(&0x86) => {
                        card.package = false;
                        card.mutations += 1;
                        card.notification = true;
                        include_bytes!("fixtures/esim/receipt.der").to_vec()
                    }
                    _ if card.package => Vec::new(),
                    _ => return Err(Error::Invalid),
                }
            }
        };
        if answer.len() > 256 {
            card.more = answer.split_off(256);
            answer.extend_from_slice(&[0x61, 0]);
        } else {
            answer.extend_from_slice(&[0x90, 0]);
        }
        let length = answer.len();
        card.reply = Some((Reply { ticket, length }, answer));
        Ok(())
    }
    fn poll(&mut self, out: &mut [u8]) -> Result<Option<Reply>, Error> {
        let Some((r, b)) = self.0.borrow_mut().reply.take() else {
            return Ok(None);
        };
        out[..b.len()].copy_from_slice(&b);
        Ok(Some(r))
    }
    fn cancel(&mut self, _: Ticket) {
        self.0.borrow_mut().cancelled += 1;
    }
}
#[derive(Default)]
struct Server {
    paths: Vec<String>,
    pending: Option<(download::Ticket, String)>,
    cancelled: usize,
    wrong_transaction: bool,
    fail_notify: bool,
}
#[derive(Clone, Default)]
struct Http(Rc<RefCell<Server>>);
impl Remote for Http {
    fn begin(
        &mut self,
        ticket: download::Ticket,
        _: RouteChoice<'_>,
        host: &str,
        path: &str,
        _: &Blob,
        _: u64,
    ) -> Result<(), Error> {
        assert_eq!(host, "smdp.example");
        let mut s = self.0.borrow_mut();
        s.paths.push(path.into());
        s.pending = Some((ticket, path.into()));
        Ok(())
    }
    fn poll<S: Store>(
        &mut self,
        store: &mut S,
        ticket: download::Ticket,
    ) -> Result<Option<Blob>, Error> {
        let mut s = self.0.borrow_mut();
        let Some((expected, path)) = s.pending.take() else {
            return Ok(None);
        };
        assert_eq!(ticket, expected);
        if s.fail_notify && path == gen_telephony::esim::es9::NOTIFY {
            return Err(Error::OutcomeUnknown);
        }
        let bytes: &[u8] = match path.as_str() {
            gen_telephony::esim::es9::INITIATE => include_bytes!("fixtures/esim/initial.json"),
            gen_telephony::esim::es9::AUTHENTICATE => include_bytes!("fixtures/esim/offer.json"),
            gen_telephony::esim::es9::PACKAGE => include_bytes!("fixtures/esim/package.json"),
            gen_telephony::esim::es9::NOTIFY => include_bytes!("fixtures/esim/success.json"),
            gen_telephony::esim::es9::CANCEL => include_bytes!("fixtures/esim/success.json"),
            _ => return Err(Error::Unsupported),
        };
        let b = if s.wrong_transaction {
            core::str::from_utf8(bytes)
                .unwrap()
                .replace("\"transactionId\":\"01\"", "\"transactionId\":\"02\"")
                .into_bytes()
        } else {
            bytes.to_vec()
        };
        Ok(Some(put(store, &b)))
    }
    fn cancel(&mut self, _: download::Ticket) {
        self.0.borrow_mut().cancelled += 1;
    }
}
fn admitted() -> (Admission, Profile) {
    let id = SubscriptionId::from_raw(1).unwrap();
    let mut s = Snapshot::EMPTY;
    s.first_unlock_done = true;
    s.locked = false;
    s.allowed = true;
    s.modem_epoch = 2;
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
    let a = Admission::from_snapshot(
        &s,
        &SubscriptionIdentity {
            stable_sim: [1; 32],
            modem_identity: [2; 32],
        },
        id,
    )
    .unwrap();
    let p = Profile::new(
        Binding::new(id, 2).unwrap(),
        1,
        "internet",
        Roles::one(Role::Internet),
        IpFamily::V4,
        None,
        None,
    )
    .unwrap();
    (a, p)
}
fn start(
    store: &mut Disk,
    card: Apdu,
    http: Http,
    a: &Admission,
    p: &Profile,
) -> Download<Apdu, Http> {
    Download::start(
        card,
        http,
        store,
        Operations([1, 2, 3, 4, 5, 6, 7]),
        a,
        RouteChoice::Cellular {
            profile: p,
            admission: a,
        },
        [0x89; 16],
        0,
        ActivationCode::parse("LPA:1$smdp.example$matching").unwrap(),
        &[
            0xa1, 13, 0x80, 4, 0x12, 0x34, 0x56, 0x78, 0xa1, 5, 0x85, 3, 15, 0, 0,
        ],
        0,
        10000,
    )
    .unwrap()
}
#[test]
fn complete_download_requires_consent_confirmation_and_notify_before_card_removal() {
    assert!(std::mem::size_of::<Download<Apdu, Http>>() <= 40 * 1024);
    let mut store = Disk::default();
    let (a, p) = admitted();
    let card = Apdu::default();
    let http = Http::default();
    let mut owner = start(&mut store, card.clone(), http.clone(), &a, &p);
    let mut consent = false;
    for now in 1..500 {
        let stage = owner
            .progress(
                &mut store,
                &a,
                RouteChoice::Cellular {
                    profile: &p,
                    admission: &a,
                },
                now,
            )
            .unwrap();
        if stage == Stage::AwaitConsent && owner.offer().is_some() {
            assert_eq!(card.0.borrow().mutations, 1);
            assert_eq!(http.0.borrow().paths.len(), 2);
            assert!(
                owner
                    .confirm(
                        &mut store,
                        &a,
                        RouteChoice::Cellular {
                            profile: &p,
                            admission: &a
                        },
                        None,
                        now
                    )
                    .is_err()
            );
            assert_eq!(owner.stage(), Stage::AwaitConsent);
            owner
                .confirm(
                    &mut store,
                    &a,
                    RouteChoice::Cellular {
                        profile: &p,
                        admission: &a,
                    },
                    Some("123456"),
                    now,
                )
                .unwrap();
            consent = true;
        }
        if stage == Stage::Complete {
            break;
        }
    }
    assert!(consent);
    assert_eq!(owner.stage(), Stage::Complete);
    assert_eq!(card.0.borrow().mutations, 3);
    assert_eq!(http.0.borrow().paths.len(), 4);
    assert_eq!(store.objects.len(), 1);
    assert!(store.max_live <= 4);
    assert!(owner.receipt().is_some());
    let recovered = download::Recovery::restore(&store.records[&1].1).unwrap();
    assert_eq!(recovered.stage, Stage::Complete);
    assert_eq!(recovered.retained[0].as_ref(), owner.receipt());
}
#[test]
fn wrong_server_transaction_never_reaches_card_authentication() {
    let mut store = Disk::default();
    let (a, p) = admitted();
    let card = Apdu::default();
    let http = Http::default();
    http.0.borrow_mut().wrong_transaction = true;
    let mut owner = start(&mut store, card.clone(), http.clone(), &a, &p);
    let mut failed = false;
    for now in 1..100 {
        if owner
            .progress(
                &mut store,
                &a,
                RouteChoice::Cellular {
                    profile: &p,
                    admission: &a,
                },
                now,
            )
            .is_err()
        {
            failed = true;
            break;
        }
    }
    assert!(failed);
    assert_eq!(card.0.borrow().mutations, 0);
    assert_eq!(owner.stage(), Stage::Unknown);
    assert_eq!(http.0.borrow().paths.len(), 1);
}
#[test]
fn interrupted_workflow_is_unknown_and_never_replayed_by_recovery() {
    let mut store = Disk::default();
    let (a, p) = admitted();
    let card = Apdu::default();
    let http = Http::default();
    let mut owner = start(&mut store, card.clone(), http.clone(), &a, &p);
    owner
        .progress(
            &mut store,
            &a,
            RouteChoice::Cellular {
                profile: &p,
                admission: &a,
            },
            1,
        )
        .unwrap();
    drop(owner);
    let before = card.0.borrow().commands.len();
    let recovered = download::Recovery::restore(&store.records[&1].1).unwrap();
    assert_eq!(recovered.stage, Stage::Unknown);
    assert_eq!(card.0.borrow().commands.len(), before);
    assert!(http.0.borrow().paths.is_empty());
}
#[test]
fn journal_failure_prevents_initial_apdu_and_http() {
    let mut store = Disk {
        fail: true,
        ..Disk::default()
    };
    let (a, p) = admitted();
    let card = Apdu::default();
    let http = Http::default();
    let result = Download::start(
        card.clone(),
        http.clone(),
        &mut store,
        Operations([1, 2, 3, 4, 5, 6, 7]),
        &a,
        RouteChoice::Cellular {
            profile: &p,
            admission: &a,
        },
        [0x89; 16],
        0,
        ActivationCode::parse("1$smdp.example$id").unwrap(),
        &[0xa1, 8, 0x80, 4, 0x12, 0x34, 0x56, 0x78, 0xa1, 0],
        0,
        100,
    );
    assert!(matches!(result, Err(Error::Unavailable)));
    assert!(card.0.borrow().commands.is_empty());
    assert!(http.0.borrow().paths.is_empty());
}

#[test]
fn package_json_streams_across_chunks_and_discards_failed_staging() {
    let mut store = Disk::default();
    let encoded = "AwMD".repeat(20000);
    let text = format!(
        "{{\"boundProfilePackage\":\"{encoded}\",\"transactionId\":\"01\",\"header\":{{\"functionExecutionStatus\":{{\"status\":\"Executed-Success\"}}}}}}"
    );
    let json = put(&mut store, text.as_bytes());
    let blob = gen_telephony::esim::es9::package_blob(&mut store, &json, &[1]).unwrap();
    assert_eq!(blob.length, 60000);
    assert_eq!(store.objects[&blob.id.0], vec![3; 60000]);
    store.discard(blob.id).unwrap();
    store.discard(json.id).unwrap();
    let text = text.replacen("AwMD", "Aw==", 1);
    let json = put(&mut store, text.as_bytes());
    assert!(gen_telephony::esim::es9::package_blob(&mut store, &json, &[1]).is_err());
    assert_eq!(store.objects.len(), 1);
}
#[test]
fn changed_profile_revision_cancels_before_any_further_apdu_or_http() {
    let mut store = Disk::default();
    let (a, p) = admitted();
    let card = Apdu::default();
    let http = Http::default();
    let mut owner = start(&mut store, card.clone(), http.clone(), &a, &p);
    owner
        .progress(
            &mut store,
            &a,
            RouteChoice::Cellular {
                profile: &p,
                admission: &a,
            },
            1,
        )
        .unwrap();
    let before = card.0.borrow().commands.len();
    let changed = Profile::new(
        p.binding(),
        2,
        "internet",
        Roles::one(Role::Internet),
        IpFamily::V4,
        None,
        None,
    )
    .unwrap();
    assert_eq!(
        owner.progress(
            &mut store,
            &a,
            RouteChoice::Cellular {
                profile: &changed,
                admission: &a
            },
            2
        ),
        Err(Error::Stale)
    );
    assert_eq!(owner.stage(), Stage::Unknown);
    assert_eq!(card.0.borrow().commands.len(), before);
    assert!(card.0.borrow().cancelled > 0);
    assert!(http.0.borrow().paths.is_empty());
}
#[path = "download/service_scenarios.rs"]
mod service_scenarios;
