//! Conservative RSP maintenance: signed cancellation and notifications still
//! held by the actual eUICC. No mutation is replayed to infer an earlier outcome.
use super::{TlvReader, es10};
use super::{
    download::{JSON_SCRATCH, Remote, Ticket as HttpTicket, persist, read},
    es9,
    lpa::{self, ApduTransport, Executor},
};
use crate::{Error, Text, carrier::HttpUrl};
use crate::{
    carrier::{ApduSession, Binding, EuiccAdmission, EuiccAuthority, RouteChoice, RouteKey},
    private_io::{Blob, Store},
};
use zeroize::{Zeroize, Zeroizing};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum CancelReason {
    UserRejected = 0,
    Postponed = 1,
    Timeout = 2,
    PolicyRejected = 3,
}
pub fn cancel_request(
    transaction: &[u8],
    reason: CancelReason,
    output: &mut [u8],
) -> Result<usize, Error> {
    if transaction.is_empty() || transaction.len() > 16 {
        return Err(Error::Invalid);
    }
    let mut tx = [0; 23];
    let n = es10::wrap(0x80, &[transaction], &mut tx)?;
    es10::wrap(0xbf41, &[&tx[..n], &[0x81, 1, reason as u8]], output)
}
pub fn cancel_response(
    bytes: &[u8],
    transaction: &[u8],
    reason: Option<CancelReason>,
) -> Result<(), Error> {
    let outer = es10::only(bytes, 0xbf41)?;
    if outer.first() == Some(&0x81) {
        return Err(Error::Rejected);
    }
    let mut root = TlvReader::new(es10::only(outer, 0xa0)?, es10::MAX_AUTH, 3)?;
    let signed = root.read()?.ok_or(Error::Invalid)?;
    let signature = root.read()?.ok_or(Error::Invalid)?;
    if signed.tag != 0x30
        || signature.tag != 0x5f37
        || signature.value.len() != 64
        || root.read()?.is_some()
    {
        return Err(Error::Invalid);
    }
    let mut r = TlvReader::new(signed.value, 128, 4)?;
    let tx = r.read()?.ok_or(Error::Invalid)?;
    let oid = r.read()?.ok_or(Error::Invalid)?;
    let why = r.read()?.ok_or(Error::Invalid)?;
    if tx.tag != 0x80 || tx.value != transaction {
        return Err(Error::Stale);
    }
    if oid.tag != 0x81
        || oid.value.is_empty()
        || oid.value.len() > 64
        || oid.value.last().is_some_and(|b| b & 128 != 0)
    {
        return Err(Error::Invalid);
    }
    if why.tag != 0x82 || why.value.len() != 1 || why.value[0] > 3 || r.read()?.is_some() {
        return Err(Error::Invalid);
    }
    if reason.is_some_and(|v| why.value != [v as u8]) {
        return Err(Error::Stale);
    }
    Ok(())
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    Install,
    Enable,
    Disable,
    Delete,
}
pub struct Notification {
    pub sequence: u32,
    pub event: Event,
    pub host: Text<253>,
}
fn number(bytes: &[u8]) -> Result<u32, Error> {
    if bytes.is_empty()
        || bytes.len() > 5
        || bytes[0] & 128 != 0
        || (bytes.len() > 1 && bytes[0] == 0 && bytes[1] & 128 == 0)
    {
        return Err(Error::Invalid);
    }
    let mut n = 0u32;
    for b in bytes {
        n = n
            .checked_mul(256)
            .and_then(|n| n.checked_add(*b as u32))
            .ok_or(Error::Bounds)?;
    }
    Ok(n)
}
pub fn metadata(bytes: &[u8]) -> Result<Notification, Error> {
    let mut r = TlvReader::new(bytes, 512, 5)?;
    let sequence = r.read()?.ok_or(Error::Invalid)?;
    let event = r.read()?.ok_or(Error::Invalid)?;
    let address = r.read()?.ok_or(Error::Invalid)?;
    if sequence.tag != 0x80 || event.tag != 0x81 || address.tag != 0x82 {
        return Err(Error::Invalid);
    }
    let sequence = number(sequence.value)?;
    let event = match event.value {
        [7, 0x80] => Event::Install,
        [6, 0x40] => Event::Enable,
        [5, 0x20] => Event::Disable,
        [4, 0x10] => Event::Delete,
        _ => return Err(Error::Unsupported),
    };
    let host = core::str::from_utf8(address.value).map_err(|_| Error::Invalid)?;
    if host.len() > 253 {
        return Err(Error::Bounds);
    }
    let mut url = [0; 261];
    url[..8].copy_from_slice(b"https://");
    url[8..8 + host.len()].copy_from_slice(host.as_bytes());
    let url =
        HttpUrl::new(core::str::from_utf8(&url[..8 + host.len()]).map_err(|_| Error::Invalid)?)?;
    if url.host() != host || url.port() != 443 {
        return Err(Error::Invalid);
    }
    if let Some(iccid) = r.read()? {
        if iccid.tag != 0x5a {
            return Err(Error::Invalid);
        }
        es10::Iccid::new(iccid.value.try_into().map_err(|_| Error::Invalid)?)?;
    }
    if r.read()?.is_some() {
        return Err(Error::Unsupported);
    }
    Ok(Notification {
        sequence,
        event,
        host: Text::new(host)?,
    })
}
pub struct List {
    items: [Option<Notification>; 16],
    len: usize,
}
impl List {
    pub fn items(&self) -> impl Iterator<Item = &Notification> {
        self.items[..self.len].iter().flatten()
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}
pub fn list(bytes: &[u8]) -> Result<List, Error> {
    let mut r = TlvReader::new(
        es10::only(es10::only(bytes, 0xbf28)?, 0xa0)?,
        es10::MAX_AUTH,
        16,
    )?;
    let mut list = List {
        items: [const { None }; 16],
        len: 0,
    };
    while let Some(value) = r.read()? {
        if value.tag != 0xbf2f || list.len == 16 {
            return Err(Error::Bounds);
        }
        let n = metadata(value.value)?;
        if list.items().any(|v| v.sequence == n.sequence) {
            return Err(Error::Invalid);
        }
        list.items[list.len] = Some(n);
        list.len += 1;
    }
    Ok(list)
}
pub fn retrieve_request(sequence: u32, output: &mut [u8]) -> Result<usize, Error> {
    let mut sent = [0; 16];
    let n = es10::notification_sent(sequence, &mut sent)?;
    let integer = es10::only(&sent[..n], 0xbf30)?;
    let mut choice = [0; 16];
    let n = es10::wrap(0xa0, &[integer], &mut choice)?;
    es10::wrap(0xbf2b, &[&choice[..n]], output)
}
pub fn pending(bytes: &[u8]) -> Result<Notification, Error> {
    let mut r = TlvReader::new(bytes, es10::MAX_AUTH, 2)?;
    let root = r.read()?.ok_or(Error::Invalid)?;
    if r.read()?.is_some() {
        return Err(Error::Invalid);
    }
    if root.tag == 0xbf37 {
        let mut r = TlvReader::new(root.value, es10::MAX_AUTH, 3)?;
        let data = r.read()?.ok_or(Error::Invalid)?;
        if data.tag != 0xbf27 {
            return Err(Error::Invalid);
        }
        let mut r = TlvReader::new(data.value, es10::MAX_AUTH, 5)?;
        let tx = r.read()?.ok_or(Error::Invalid)?;
        super::lpa::installation_result(bytes, tx.value)?;
        let m = r.read()?.ok_or(Error::Invalid)?;
        return metadata(m.value);
    }
    if root.tag != 0x30 {
        return Err(Error::Unsupported);
    }
    let mut r = TlvReader::new(root.value, es10::MAX_AUTH, 5)?;
    let m = r.read()?.ok_or(Error::Invalid)?;
    if m.tag != 0xbf2f {
        return Err(Error::Invalid);
    }
    let notification = metadata(m.value)?;
    if notification.event == Event::Install {
        return Err(Error::Invalid);
    }
    let sig = r.read()?.ok_or(Error::Invalid)?;
    if sig.tag != 0x5f37 || sig.value.len() != 64 {
        return Err(Error::Invalid);
    }
    for _ in 0..2 {
        let cert = r.read()?.ok_or(Error::Invalid)?;
        if cert.tag != 0x30 || cert.value.is_empty() {
            return Err(Error::Invalid);
        }
    }
    if r.read()?.is_some() {
        return Err(Error::Unsupported);
    }
    Ok(notification)
}
pub fn retrieved(bytes: &[u8], sequence: u32) -> Result<(Notification, &[u8]), Error> {
    let value = es10::only(es10::only(bytes, 0xbf2b)?, 0xa0)?;
    let n = pending(value)?;
    if n.sequence != sequence {
        return Err(Error::Stale);
    }
    Ok((n, value))
}
pub fn request_sequence(bytes: &[u8]) -> Result<u32, Error> {
    number(es10::only(
        es10::only(es10::only(bytes, 0xbf2b)?, 0xa0)?,
        0x80,
    )?)
}
pub fn request_reason(bytes: &[u8]) -> Result<CancelReason, Error> {
    let mut r = TlvReader::new(es10::only(bytes, 0xbf41)?, 32, 3)?;
    let tx = r.read()?.ok_or(Error::Invalid)?;
    let reason = r.read()?.ok_or(Error::Invalid)?;
    if tx.tag != 0x80 || reason.tag != 0x81 || r.read()?.is_some() {
        return Err(Error::Invalid);
    }
    match reason.value {
        [0] => Ok(CancelReason::UserRejected),
        [1] => Ok(CancelReason::Postponed),
        [2] => Ok(CancelReason::Timeout),
        [3] => Ok(CancelReason::PolicyRejected),
        _ => Err(Error::Unsupported),
    }
}
/// References retained by an authenticated maintenance checkpoint. Used only
/// by its owning coordinator after explicit recovery/retirement, never by UI.
pub struct Retained {
    pub blobs: [Option<Blob>; 2],
    pub child: Option<u64>,
}
pub fn retained(bytes: &[u8]) -> Result<Retained, Error> {
    if bytes.len() < 157
        || bytes.len() > 1024
        || &bytes[..4] != b"RSM2"
        || !(1..=8).contains(&bytes[20])
        || bytes[21] > 1
        || bytes[22] > 16
    {
        return Err(Error::Invalid);
    }
    let child = u64::from_be_bytes(bytes[145..153].try_into().map_err(|_| Error::Invalid)?);
    let operation = u64::from_be_bytes(bytes[4..12].try_into().map_err(|_| Error::Invalid)?);
    if operation == 0 || child == operation {
        return Err(Error::Invalid);
    }
    let mut p = 153;
    let mut blobs = [None, None];
    for slot in &mut blobs {
        let flag = *bytes.get(p).ok_or(Error::Bounds)?;
        p += 1;
        match flag {
            0 => {}
            1 => {
                let b = bytes.get(p..p + 44).ok_or(Error::Bounds)?;
                let id = crate::private_io::BlobId(u64::from_be_bytes(
                    b[..8].try_into().map_err(|_| Error::Invalid)?,
                ));
                let length = u32::from_be_bytes(b[8..12].try_into().map_err(|_| Error::Invalid)?);
                if id.0 == 0 || length == 0 {
                    return Err(Error::Invalid);
                }
                *slot = Some(Blob {
                    id,
                    length,
                    sha256: b[12..].try_into().map_err(|_| Error::Invalid)?,
                });
                p += 44;
            }
            _ => return Err(Error::Invalid),
        }
    }
    let n = u16::from_be_bytes(
        bytes
            .get(p..p + 2)
            .ok_or(Error::Bounds)?
            .try_into()
            .map_err(|_| Error::Invalid)?,
    ) as usize;
    p += 2;
    if n > 253 || p + n != bytes.len() {
        return Err(Error::Invalid);
    }
    core::str::from_utf8(&bytes[p..]).map_err(|_| Error::Invalid)?;
    Ok(Retained {
        blobs,
        child: (child != 0).then_some(child),
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum State {
    Listing = 1,
    Retrieving = 2,
    Sending = 3,
    Removing = 4,
    Completed = 5,
    Cancelled = 6,
    Unknown = 7,
    Cancelling = 8,
}
#[derive(Clone, Copy, Eq, PartialEq)]
enum Mode {
    Notifications,
    Cancel,
}
/// One explicit maintenance run. A new run may enumerate notifications still
/// held by the card after an interrupted delivery, but never retries a profile
/// install/enable/disable/delete. HTTP errors stop this run without replay.
pub struct Maintenance<A: ApduTransport, H: Remote> {
    apdu: Option<A>,
    executor: Option<Executor<A>>,
    remote: H,
    operation: u64,
    revision: u64,
    child: u64,
    state: State,
    mode: Mode,
    binding: Binding,
    session: ApduSession,
    eid: [u8; 16],
    modem: [u8; 32],
    card: [u8; 32],
    route: RouteKey,
    transaction: [u8; 16],
    transaction_len: usize,
    host: Text<253>,
    expected_host: Text<253>,
    sequences: [u32; 16],
    count: usize,
    index: usize,
    current: Option<Blob>,
    body: Option<Blob>,
    ticket: Option<HttpTicket>,
    deadline: u64,
    last_now: u64,
}
impl<A: ApduTransport, H: Remote> Maintenance<A, H> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        apdu: A,
        remote: H,
        operation: u64,
        admission: &EuiccAdmission,
        route: RouteChoice<'_>,
        transaction: &[u8],
        host: &str,
        mode: Mode,
        now: u64,
        deadline: u64,
    ) -> Result<Self, Error> {
        if operation == 0 || transaction.len() > 16 || now >= deadline {
            return Err(Error::Invalid);
        }
        let mut tx = [0; 16];
        tx[..transaction.len()].copy_from_slice(transaction);
        Ok(Self {
            apdu: Some(apdu),
            executor: None,
            remote,
            operation,
            revision: 0,
            child: 0,
            state: State::Listing,
            mode,
            binding: admission.binding(),
            session: admission.session(),
            eid: *admission.eid(),
            modem: *admission.modem_identity(),
            card: *admission.stable_sim(),
            route: route.key()?,
            transaction: tx,
            transaction_len: transaction.len(),
            host: Text::new(host)?,
            expected_host: Text::new(host)?,
            sequences: [0; 16],
            count: 0,
            index: 0,
            current: None,
            body: None,
            ticket: None,
            deadline,
            last_now: now,
        })
    }
    #[allow(clippy::too_many_arguments)]
    pub fn notifications<S: Store>(
        apdu: A,
        remote: H,
        store: &mut S,
        operation: u64,
        admission: &EuiccAdmission,
        route: RouteChoice<'_>,
        expected_transaction: &[u8],
        expected_host: &str,
        now: u64,
        deadline: u64,
    ) -> Result<Self, Error> {
        let mut owner = Self::new(
            apdu,
            remote,
            operation,
            admission,
            route,
            expected_transaction,
            expected_host,
            Mode::Notifications,
            now,
            deadline,
        )?;
        owner.commit(store, State::Listing)?;
        let [id] = store.reserve_operations()?;
        owner.child = id;
        owner.commit(store, State::Listing)?;
        let mut ex = Executor::query(
            owner.apdu.take().ok_or(Error::Stale)?,
            store,
            id,
            admission,
            owner.eid,
            owner.session.channel,
            lpa::Action::ListNotifications,
        )?;
        ex.begin(store, admission, now, deadline)?;
        owner.executor = Some(ex);
        Ok(owner)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn cancel<S: Store>(
        apdu: A,
        remote: H,
        store: &mut S,
        operation: u64,
        admission: &EuiccAdmission,
        route: RouteChoice<'_>,
        transaction: &[u8],
        host: &str,
        reason: CancelReason,
        now: u64,
        deadline: u64,
    ) -> Result<Self, Error> {
        if transaction.is_empty() || host.is_empty() {
            return Err(Error::Invalid);
        }
        let mut owner = Self::new(
            apdu,
            remote,
            operation,
            admission,
            route,
            transaction,
            host,
            Mode::Cancel,
            now,
            deadline,
        )?;
        owner.commit(store, State::Cancelling)?;
        let [id] = store.reserve_operations()?;
        owner.child = id;
        owner.commit(store, State::Cancelling)?;
        let mut ex = Executor::cancel_session(
            owner.apdu.take().ok_or(Error::Stale)?,
            store,
            id,
            admission,
            owner.eid,
            owner.session.channel,
            transaction,
            reason,
        )?;
        ex.begin(store, admission, now, deadline)?;
        owner.executor = Some(ex);
        Ok(owner)
    }
    pub fn state(&self) -> State {
        self.state
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn receipt(&self) -> Option<&Blob> {
        if self.state == State::Completed && self.transaction_len != 0 {
            self.current.as_ref()
        } else {
            None
        }
    }
    fn commit<S: Store>(&mut self, store: &mut S, state: State) -> Result<(), Error> {
        let rev = self.revision.checked_add(1).ok_or(Error::Exhausted)?;
        let mut b = Zeroizing::new([0; 1024]);
        let mut pos = 0;
        for bytes in [
            b"RSM2".as_slice(),
            &self.operation.to_be_bytes(),
            &rev.to_be_bytes(),
            &[
                state as u8,
                u8::from(self.mode == Mode::Cancel),
                self.transaction_len as u8,
            ],
            &self.eid,
            &self.modem,
            &self.card,
            &self.transaction,
            &[self.session.port.slot, self.session.port.port],
            &self.route.id.to_be_bytes(),
            &self.route.generation.to_be_bytes(),
            &self.route.revision.to_be_bytes(),
            &self.child.to_be_bytes(),
        ] {
            b[pos..pos + bytes.len()].copy_from_slice(bytes);
            pos += bytes.len();
        }
        for blob in [&self.current, &self.body] {
            b[pos] = u8::from(blob.is_some());
            pos += 1;
            if let Some(blob) = blob {
                for bytes in [
                    &blob.id.0.to_be_bytes()[..],
                    &blob.length.to_be_bytes(),
                    &blob.sha256,
                ] {
                    b[pos..pos + bytes.len()].copy_from_slice(bytes);
                    pos += bytes.len();
                }
            }
        }
        let host = self.host.as_str().as_bytes();
        b[pos..pos + 2].copy_from_slice(&(host.len() as u16).to_be_bytes());
        pos += 2;
        b[pos..pos + host.len()].copy_from_slice(host);
        pos += host.len();
        store.checkpoint(self.operation, rev, &b[..pos])?;
        self.revision = rev;
        self.state = state;
        Ok(())
    }
    fn admit(
        &self,
        admission: &EuiccAdmission,
        route: RouteChoice<'_>,
        now: u64,
    ) -> Result<(), Error> {
        if admission.binding() != self.binding
            || admission.session() != self.session
            || admission.eid() != &self.eid
            || admission.modem_identity() != &self.modem
            || admission.stable_sim() != &self.card
            || route.key()? != self.route
        {
            return Err(Error::Stale);
        }
        if now < self.last_now {
            return Err(Error::Invalid);
        }
        if now >= self.deadline {
            return Err(Error::OutcomeUnknown);
        }
        Ok(())
    }
    fn next<S: Store>(
        &mut self,
        store: &mut S,
        admission: &EuiccAdmission,
        now: u64,
    ) -> Result<(), Error> {
        if self.index == self.count {
            return self.commit(
                store,
                if self.transaction_len == 0 {
                    State::Completed
                } else {
                    State::Unknown
                },
            );
        }
        self.commit(store, State::Retrieving)?;
        let [id] = store.reserve_operations()?;
        self.child = id;
        self.commit(store, State::Retrieving)?;
        let mut ex = Executor::retrieve_notification(
            self.apdu.take().ok_or(Error::Stale)?,
            store,
            id,
            admission,
            self.eid,
            self.session.channel,
            self.sequences[self.index],
        )?;
        ex.begin(store, admission, now, self.deadline)?;
        self.executor = Some(ex);
        Ok(())
    }
    pub fn progress<S: Store>(
        &mut self,
        store: &mut S,
        admission: &EuiccAdmission,
        route: RouteChoice<'_>,
        now: u64,
    ) -> Result<State, Error> {
        if matches!(
            self.state,
            State::Completed | State::Cancelled | State::Unknown
        ) {
            return Ok(self.state);
        }
        let result = (|| {
            self.admit(admission, route, now)?;
            self.last_now = now;
            self.progress_inner(store, admission, route, now)
        })();
        if result.is_err() {
            self.revoke_local();
            let _ = self.commit(store, State::Unknown);
        }
        result
    }
    fn progress_inner<S: Store>(
        &mut self,
        store: &mut S,
        admission: &EuiccAdmission,
        route: RouteChoice<'_>,
        now: u64,
    ) -> Result<State, Error> {
        if let Some(ex) = self.executor.as_mut() {
            match ex.progress(store, admission, now)? {
                lpa::State::Completed => {}
                lpa::State::Rejected => return Err(Error::Rejected),
                lpa::State::Unknown => return Err(Error::OutcomeUnknown),
                _ => return Ok(self.state),
            }
            let request = ex.record().request().id;
            let result = ex.record().result().cloned().ok_or(Error::Invalid)?;
            let operation = ex.record().operation();
            self.apdu = Some(ex.take_transport()?);
            self.executor = None;
            let mut bytes = Zeroizing::new([0; es10::MAX_AUTH]);
            let n = read(store, &result, &mut bytes[..])?;
            match self.state {
                State::Listing => {
                    let list = list(&bytes[..n])?;
                    for item in list.items() {
                        if self.transaction_len == 0 || item.event == Event::Install {
                            self.sequences[self.count] = item.sequence;
                            self.count += 1;
                        }
                    }
                    self.sequences[..self.count].sort_unstable();
                    self.commit(store, State::Retrieving)?;
                    store.discard(request)?;
                    store.discard(result.id)?;
                    store.retire_checkpoint(operation)?;
                    self.next(store, admission, now)?;
                }
                State::Retrieving | State::Cancelling => {
                    let payload = if self.mode == Mode::Cancel {
                        &bytes[..n]
                    } else {
                        let (notification, payload) =
                            retrieved(&bytes[..n], self.sequences[self.index])?;
                        if self.transaction_len != 0
                            && super::lpa::installation_result(
                                payload,
                                &self.transaction[..self.transaction_len],
                            )
                            .is_err()
                        {
                            self.index += 1;
                            self.commit(store, State::Retrieving)?;
                            store.discard(request)?;
                            store.discard(result.id)?;
                            store.retire_checkpoint(operation)?;
                            self.next(store, admission, now)?;
                            return Ok(self.state);
                        }
                        if !self.expected_host.as_str().is_empty()
                            && notification.host.as_str() != self.expected_host.as_str()
                        {
                            return Err(Error::Stale);
                        }
                        self.host = notification.host;
                        payload
                    };
                    let path = if self.mode == Mode::Cancel {
                        es9::CANCEL
                    } else {
                        es9::NOTIFY
                    };
                    let mut json = Zeroizing::new([0; JSON_SCRATCH]);
                    let n = es9::request(
                        path,
                        &self.transaction[..self.transaction_len],
                        payload,
                        &mut json[..],
                    )?;
                    self.current = Some(result);
                    self.body = Some(persist(store, &json[..n])?);
                    self.commit(store, State::Sending)?;
                    store.discard(request)?;
                    store.retire_checkpoint(operation)?;
                    let ticket = HttpTicket {
                        operation: self.operation,
                        revision: self.revision,
                        binding: self.binding,
                    };
                    self.ticket = Some(ticket);
                    self.remote.begin(
                        ticket,
                        route,
                        self.host.as_str(),
                        path,
                        self.body.as_ref().ok_or(Error::Invalid)?,
                        self.deadline,
                    )?;
                }
                State::Removing => {
                    self.index += 1;
                    self.commit(store, State::Completed)?;
                    store.discard(request)?;
                    store.discard(result.id)?;
                    store.retire_checkpoint(operation)?;
                    if self.transaction_len == 0 {
                        if let Some(current) = self.current.take() {
                            store.discard(current.id)?;
                        }
                        self.next(store, admission, now)?;
                    }
                }
                _ => return Err(Error::Invalid),
            }
            return Ok(self.state);
        }
        let Some(ticket) = self.ticket else {
            return Ok(self.state);
        };
        let Some(response) = self.remote.poll(store, ticket)? else {
            return Ok(self.state);
        };
        self.ticket = None;
        let mut json = Zeroizing::new([0; 4096]);
        let n = read(store, &response, &mut json[..])?;
        es9::empty_success(&json[..n])?;
        if self.mode == Mode::Cancel {
            self.commit(store, State::Cancelled)?;
        } else {
            self.commit(store, State::Removing)?;
            // The durable state records the accepted notification before
            // releasing response/upload blobs or issuing the removal APDU.
            store.discard(response.id)?;
            if let Some(body) = self.body.take() {
                store.discard(body.id)?;
            }
            let [id] = store.reserve_operations()?;
            self.child = id;
            self.commit(store, State::Removing)?;
            let mut ex = Executor::notification_sent(
                self.apdu.take().ok_or(Error::Stale)?,
                store,
                id,
                admission,
                self.eid,
                self.session.channel,
                self.sequences[self.index],
            )?;
            ex.begin(store, admission, now, self.deadline)?;
            self.executor = Some(ex);
            return Ok(self.state);
        }
        store.discard(response.id)?;
        if let Some(body) = self.body.take() {
            store.discard(body.id)?;
        }
        Ok(self.state)
    }
    pub fn revoke_local(&mut self) {
        if let Some(ticket) = self.ticket.take() {
            self.remote.cancel(ticket);
        }
        if let Some(ex) = self.executor.as_mut() {
            ex.cancel();
        }
        if !matches!(self.state, State::Completed | State::Cancelled) {
            self.state = State::Unknown;
        }
    }
    pub fn revoke<S: Store>(&mut self, store: &mut S) -> Result<(), Error> {
        self.revoke_local();
        if self.state == State::Unknown {
            self.commit(store, State::Unknown)?;
        }
        Ok(())
    }
}
impl<A: ApduTransport, H: Remote> Drop for Maintenance<A, H> {
    fn drop(&mut self) {
        self.revoke_local();
        self.eid.zeroize();
        self.modem.zeroize();
        self.card.zeroize();
        self.transaction.zeroize();
    }
}
