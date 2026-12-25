//! Consumer activation-code workflow over injected HTTPS and eUICC owners.
//! Every irreversible command is journaled first. A process restart preserves
//! uncertainty; it never silently resubmits an ES9 POST or a STORE DATA mutation.
use super::{
    ActivationCode, es9, es10,
    lpa::{self, ApduTransport, Executor},
};
use crate::{
    Error,
    carrier::{ApduSession, Binding, EuiccAuthority, RouteChoice, RouteKey, RouteKind},
    private_io::{Blob, BlobId, CHUNK_BYTES, Store},
};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

pub const JSON_SCRATCH: usize = 32768;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
    pub operation: u64,
    pub revision: u64,
    pub binding: Binding,
}
/// Trusted HTTPS-only transport. begin must bind TLS verification to `host`,
/// use the selected profile route, and reject redirects/retries. poll publishes
/// a sealed immutable response only after successful HTTP framing/status/type.
pub trait Remote {
    fn begin(
        &mut self,
        ticket: Ticket,
        route: RouteChoice<'_>,
        host: &str,
        path: &str,
        body: &Blob,
        deadline: u64,
    ) -> Result<(), Error>;
    fn poll<S: Store>(&mut self, store: &mut S, ticket: Ticket) -> Result<Option<Blob>, Error>;
    fn cancel(&mut self, ticket: Ticket);
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Stage {
    Info = 1,
    Challenge = 2,
    Initiate = 3,
    Authenticate = 4,
    AwaitConsent = 5,
    Prepare = 6,
    Package = 7,
    Install = 8,
    Complete = 9,
    Unknown = 10,
    Notify = 11,
    NotificationRemoval = 12,
}
/// Seven independently reserved, globally unique journal identities: workflow,
/// Info1, Challenge, AuthenticateServer, PrepareDownload, LoadBPP, NotificationSent. The caller's
/// durable allocator must never issue these identities to another operation.
pub struct Operations(pub [u64; 7]);
pub struct Download<A: ApduTransport, H: Remote> {
    apdu: Option<A>,
    executor: Option<Executor<A>>,
    remote: H,
    operations: Operations,
    stage: Stage,
    revision: u64,
    binding: Binding,
    session: Option<ApduSession>,
    stable: [u8; 32],
    modem: [u8; 32],
    profile: u64,
    route: RouteKey,
    eid: [u8; 16],
    channel: u8,
    activation: ActivationCode,
    device: [u8; 128],
    device_len: usize,
    info: [u8; 4096],
    info_len: usize,
    challenge: [u8; 16],
    transaction: [u8; 16],
    transaction_len: usize,
    current: Option<Blob>,
    remote_request: Option<Blob>,
    ticket: Option<Ticket>,
    deadline: u64,
    last_now: u64,
}
pub(crate) fn persist<S: Store>(store: &mut S, bytes: &[u8]) -> Result<Blob, Error> {
    let id = store.reserve(bytes.len() as u32)?;
    let result = (|| {
        for (i, part) in bytes.chunks(CHUNK_BYTES).enumerate() {
            store.append(id, (i * CHUNK_BYTES) as u32, part)?;
        }
        store.seal(id, bytes.len() as u32, Sha256::digest(bytes).into())
    })();
    if result.is_err() {
        let _ = store.discard(id);
    }
    result
}
pub(crate) fn read<S: Store>(store: &mut S, blob: &Blob, out: &mut [u8]) -> Result<usize, Error> {
    let length = blob.length as usize;
    if length > out.len() {
        return Err(Error::Bounds);
    }
    for (i, part) in out[..length].chunks_mut(CHUNK_BYTES).enumerate() {
        if store.read(blob, (i * CHUNK_BYTES) as u32, part)? != part.len() {
            return Err(Error::Bounds);
        }
    }
    Ok(length)
}
impl<A: ApduTransport, H: Remote> Download<A, H> {
    #[allow(clippy::too_many_arguments)]
    pub fn start<S: Store>(
        apdu: A,
        remote: H,
        store: &mut S,
        operations: Operations,
        admission: &impl EuiccAuthority,
        route: RouteChoice<'_>,
        eid: [u8; 16],
        channel: u8,
        activation: ActivationCode,
        device_info: &[u8],
        now: u64,
        deadline: u64,
    ) -> Result<Self, Error> {
        if device_info.len() > 128 || deadline <= now {
            return Err(Error::Invalid);
        }
        let route_key = route.key()?;
        admission.check_target(&eid, channel)?;
        es10::validate_device_info(device_info)?;
        for (i, id) in operations.0.iter().enumerate() {
            if *id == 0 || operations.0[..i].contains(id) {
                return Err(Error::Invalid);
            }
        }
        let mut device = [0; 128];
        device[..device_info.len()].copy_from_slice(device_info);
        let mut owner = Self {
            apdu: Some(apdu),
            executor: None,
            remote,
            operations,
            stage: Stage::Info,
            revision: 0,
            binding: admission.binding(),
            session: admission.apdu_session(),
            stable: *admission.stable_sim(),
            modem: *admission.modem_identity(),
            profile: route_key.revision,
            route: route_key,
            eid,
            channel,
            activation,
            device,
            device_len: device_info.len(),
            info: [0; 4096],
            info_len: 0,
            challenge: [0; 16],
            transaction: [0; 16],
            transaction_len: 0,
            current: None,
            remote_request: None,
            ticket: None,
            deadline,
            last_now: now,
        };
        owner.commit(store, Stage::Info)?;
        let mut ex = Executor::query(
            owner.apdu.take().ok_or(Error::Stale)?,
            store,
            owner.operations.0[1],
            admission,
            eid,
            channel,
            lpa::Action::Info,
        )?;
        ex.begin(store, admission, now, deadline)?;
        owner.executor = Some(ex);
        Ok(owner)
    }
    pub fn stage(&self) -> Stage {
        self.stage
    }
    pub fn operation(&self) -> u64 {
        self.operations.0[0]
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn transaction(&self) -> &[u8] {
        &self.transaction[..self.transaction_len]
    }
    pub fn server(&self) -> &str {
        self.activation.server()
    }
    pub fn offer_summary<S: Store>(
        &self,
        store: &mut S,
    ) -> Result<gen_app_contract::connectivity::esim::Offer, Error> {
        let blob = self.offer().ok_or(Error::Busy)?;
        let mut input = Zeroizing::new([0; JSON_SCRATCH]);
        let mut scratch = Zeroizing::new([0; JSON_SCRATCH]);
        let n = read(store, blob, &mut input[..])?;
        es9::offer_summary(&input[..n], self.transaction(), &mut scratch[..])
    }
    /// Only present while awaiting explicit trusted UI consent. Metadata must
    /// be rendered from this validated offer before confirm is called.
    pub fn offer(&self) -> Option<&Blob> {
        if self.stage == Stage::AwaitConsent {
            self.current.as_ref()
        } else {
            None
        }
    }
    pub fn receipt(&self) -> Option<&Blob> {
        if self.stage == Stage::Complete {
            self.current.as_ref()
        } else {
            None
        }
    }
    fn admit(
        &mut self,
        admission: &impl EuiccAuthority,
        route: RouteChoice<'_>,
        now: u64,
    ) -> Result<(), Error> {
        if admission.binding() != self.binding
            || admission.apdu_session() != self.session
            || admission.stable_sim() != &self.stable
            || admission.modem_identity() != &self.modem
            || route.key()? != self.route
        {
            return Err(Error::Stale);
        }
        admission.check_target(&self.eid, self.channel)?;
        if now < self.last_now {
            return Err(Error::Invalid);
        }
        self.last_now = now;
        if now >= self.deadline && self.stage != Stage::Complete {
            return Err(Error::OutcomeUnknown);
        }
        Ok(())
    }
    fn commit<S: Store>(&mut self, store: &mut S, stage: Stage) -> Result<(), Error> {
        let revision = self.revision.checked_add(1).ok_or(Error::Exhausted)?;
        let mut bytes = Zeroizing::new([0; 320]);
        bytes[..4].copy_from_slice(b"RSD2");
        bytes[4] = stage as u8;
        bytes[5] = self.transaction_len as u8;
        bytes[6..22].copy_from_slice(&self.transaction);
        bytes[22..38].copy_from_slice(&self.eid);
        bytes[38..70].copy_from_slice(&self.modem);
        bytes[70..102].copy_from_slice(&self.stable);
        bytes[102..110].copy_from_slice(&self.profile.to_be_bytes());
        bytes[110..118].copy_from_slice(&revision.to_be_bytes());
        let mut pos = 118;
        for id in self.operations.0 {
            bytes[pos..pos + 8].copy_from_slice(&id.to_be_bytes());
            pos += 8;
        }
        for blob in [&self.current, &self.remote_request] {
            bytes[pos] = u8::from(blob.is_some());
            pos += 1;
            if let Some(blob) = blob {
                bytes[pos..pos + 8].copy_from_slice(&blob.id.0.to_be_bytes());
                bytes[pos + 8..pos + 12].copy_from_slice(&blob.length.to_be_bytes());
                bytes[pos + 12..pos + 44].copy_from_slice(&blob.sha256);
                pos += 44;
            }
        }
        bytes[pos] = match self.route.kind {
            RouteKind::Cellular => 0,
            RouteKind::Wifi => 1,
        };
        pos += 1;
        for value in [self.route.id, self.route.generation, self.route.revision] {
            bytes[pos..pos + 8].copy_from_slice(&value.to_be_bytes());
            pos += 8;
        }
        store.checkpoint(self.operations.0[0], revision, &bytes[..pos])?;
        self.revision = revision;
        self.stage = stage;
        Ok(())
    }
    fn send<S: Store>(
        &mut self,
        store: &mut S,
        route: RouteChoice<'_>,
        path: &str,
        body: Blob,
        stage: Stage,
    ) -> Result<(), Error> {
        self.remote_request = Some(body);
        self.commit(store, stage)?;
        let ticket = Ticket {
            operation: self.operations.0[0],
            revision: self.revision,
            binding: self.binding,
        };
        self.ticket = Some(ticket);
        self.remote.begin(
            ticket,
            route,
            self.activation.server(),
            path,
            self.remote_request.as_ref().ok_or(Error::Invalid)?,
            self.deadline,
        )
    }
    /// A progress call polls one transport. Parsing/transcript transitions run
    /// in the preemptible Background service, never Resident, UI or IRQ context.
    pub fn progress<S: Store>(
        &mut self,
        store: &mut S,
        admission: &impl EuiccAuthority,
        route: RouteChoice<'_>,
        now: u64,
    ) -> Result<Stage, Error> {
        if self.stage == Stage::Complete {
            return Ok(Stage::Complete);
        }
        let result = (|| {
            self.admit(admission, route, now)?;
            self.progress_inner(store, admission, route, now)
        })();
        if result.is_err() {
            self.cancel();
            let _ = self.commit(store, Stage::Unknown);
        }
        result
    }
    fn progress_inner<S: Store>(
        &mut self,
        store: &mut S,
        admission: &impl EuiccAuthority,
        route: RouteChoice<'_>,
        now: u64,
    ) -> Result<Stage, Error> {
        if let Some(ex) = self.executor.as_mut() {
            match ex.progress(store, admission, now)? {
                lpa::State::Completed => {}
                lpa::State::Rejected => return Err(Error::Rejected),
                lpa::State::Unknown => return Err(Error::OutcomeUnknown),
                _ => return Ok(self.stage),
            }
            let result = ex.record().result().cloned().ok_or(Error::Invalid)?;
            let request = ex.record().request().id;
            self.apdu = Some(ex.take_transport()?);
            self.executor = None;
            let mut input = Zeroizing::new([0; es10::MAX_AUTH]);
            let n = read(store, &result, &mut input[..])?;
            match self.stage {
                Stage::Info => {
                    if n > self.info.len() {
                        return Err(Error::Bounds);
                    }
                    self.info[..n].copy_from_slice(&input[..n]);
                    self.info_len = n;
                    self.commit(store, Stage::Challenge)?;
                    store.discard(request)?;
                    store.discard(result.id)?;
                    let mut ex = Executor::query(
                        self.apdu.take().ok_or(Error::Stale)?,
                        store,
                        self.operations.0[2],
                        admission,
                        self.eid,
                        self.channel,
                        lpa::Action::Challenge,
                    )?;
                    ex.begin(store, admission, now, self.deadline)?;
                    self.executor = Some(ex);
                }
                Stage::Challenge => {
                    self.challenge = es10::challenge(&input[..n])?;
                    let mut json = Zeroizing::new([0; JSON_SCRATCH]);
                    let n = es9::initiate(
                        &self.challenge,
                        &self.info[..self.info_len],
                        self.activation.server(),
                        &mut json[..],
                    )?;
                    let body = persist(store, &json[..n])?;
                    self.info.zeroize();
                    self.info_len = 0;
                    self.send(store, route, es9::INITIATE, body, Stage::Initiate)?;
                    store.discard(request)?;
                    store.discard(result.id)?;
                }
                Stage::Authenticate | Stage::Prepare => {
                    let (path, next) = if self.stage == Stage::Authenticate {
                        (es9::AUTHENTICATE, Stage::AwaitConsent)
                    } else {
                        (es9::PACKAGE, Stage::Package)
                    };
                    let mut json = Zeroizing::new([0; JSON_SCRATCH]);
                    let n = es9::request(
                        path,
                        &self.transaction[..self.transaction_len],
                        &input[..n],
                        &mut json[..],
                    )?;
                    let body = persist(store, &json[..n])?;
                    self.send(store, route, path, body, next)?;
                    store.discard(request)?;
                    store.discard(result.id)?;
                }
                Stage::Install => {
                    self.current = Some(result);
                    self.commit(store, Stage::Notify)?;
                    let (_, host) = es10::installation_notification(&input[..n])?;
                    if host != self.activation.server() {
                        return Err(Error::Unsupported);
                    }
                    let mut json = Zeroizing::new([0; JSON_SCRATCH]);
                    let n = es9::request(
                        es9::NOTIFY,
                        &self.transaction[..self.transaction_len],
                        &input[..n],
                        &mut json[..],
                    )?;
                    let body = persist(store, &json[..n])?;
                    self.send(store, route, es9::NOTIFY, body, Stage::Notify)?;
                    store.discard(request)?;
                }
                Stage::NotificationRemoval => {
                    self.commit(store, Stage::Complete)?;
                    store.discard(request)?;
                    store.discard(result.id)?;
                }
                _ => return Err(Error::Invalid),
            }
            return Ok(self.stage);
        }
        let Some(ticket) = self.ticket else {
            return Ok(self.stage);
        };
        let Some(response) = self.remote.poll(store, ticket)? else {
            return Ok(self.stage);
        };
        self.ticket = None;
        let notification = self.stage == Stage::Notify;
        if !notification {
            self.current = Some(response.clone());
        }
        let mut input = Zeroizing::new([0; JSON_SCRATCH]);
        let mut decoded = Zeroizing::new([0; JSON_SCRATCH]);
        let mut command = Zeroizing::new([0; es10::MAX_AUTH]);
        match self.stage {
            Stage::Initiate => {
                let n = read(store, &response, &mut input[..])?;
                let initial = es9::initial(&input[..n], &mut decoded[..])?;
                self.transaction = initial.transaction;
                self.transaction_len = initial.transaction_len;
                let ex = Executor::authenticate(
                    self.apdu.take().ok_or(Error::Stale)?,
                    store,
                    self.operations.0[3],
                    admission,
                    self.eid,
                    self.channel,
                    &self.transaction[..self.transaction_len],
                    &self.challenge,
                    self.activation.server(),
                    self.activation.matching_id(),
                    &self.device[..self.device_len],
                    &initial.server,
                    &mut command[..],
                )?;
                self.executor = Some(ex);
                self.commit(store, Stage::Authenticate)?;
                self.executor.as_mut().ok_or(Error::Invalid)?.begin(
                    store,
                    admission,
                    now,
                    self.deadline,
                )?;
            }
            Stage::AwaitConsent => {
                let n = read(store, &response, &mut input[..])?;
                es9::offer(
                    &input[..n],
                    &self.transaction[..self.transaction_len],
                    &mut decoded[..],
                )?;
                self.commit(store, Stage::AwaitConsent)?;
            }
            Stage::Package => {
                let package =
                    es9::package_blob(store, &response, &self.transaction[..self.transaction_len])?;
                let ex = Executor::install_blob(
                    self.apdu.take().ok_or(Error::Stale)?,
                    store,
                    self.operations.0[5],
                    admission,
                    self.eid,
                    self.channel,
                    &self.transaction[..self.transaction_len],
                    package,
                )?;
                self.executor = Some(ex);
                self.commit(store, Stage::Install)?;
                self.executor.as_mut().ok_or(Error::Invalid)?.begin(
                    store,
                    admission,
                    now,
                    self.deadline,
                )?;
            }
            Stage::Notify => {
                let n = read(store, &response, &mut input[..])?;
                es9::empty_success(&input[..n])?;
                let receipt = self.current.as_ref().ok_or(Error::Invalid)?;
                let n = read(store, receipt, &mut input[..])?;
                let (sequence, host) = es10::installation_notification(&input[..n])?;
                if host != self.activation.server() {
                    return Err(Error::Stale);
                }
                let ex = Executor::notification_sent(
                    self.apdu.take().ok_or(Error::Stale)?,
                    store,
                    self.operations.0[6],
                    admission,
                    self.eid,
                    self.channel,
                    sequence,
                )?;
                self.executor = Some(ex);
                self.commit(store, Stage::NotificationRemoval)?;
                self.executor.as_mut().ok_or(Error::Invalid)?.begin(
                    store,
                    admission,
                    now,
                    self.deadline,
                )?;
            }
            _ => return Err(Error::Invalid),
        }
        if let Some(body) = self.remote_request.take() {
            store.discard(body.id)?;
        }
        if self.stage != Stage::AwaitConsent {
            if !notification {
                self.current = None;
            }
            store.discard(response.id)?;
        }
        Ok(self.stage)
    }
    /// Explicit profile consent and, if requested by signed SMDP data, the
    /// confirmation code. This is never inferred from a transport response.
    pub fn confirm<S: Store>(
        &mut self,
        store: &mut S,
        admission: &impl EuiccAuthority,
        route: RouteChoice<'_>,
        confirmation: Option<&str>,
        now: u64,
    ) -> Result<(), Error> {
        if let Err(error) = self.admit(admission, route, now) {
            self.cancel();
            let _ = self.commit(store, Stage::Unknown);
            return Err(error);
        }
        if self.stage != Stage::AwaitConsent || self.ticket.is_some() {
            return Err(Error::Busy);
        }
        let response = self.current.as_ref().ok_or(Error::Invalid)?;
        let id = response.id;
        let mut input = Zeroizing::new([0; JSON_SCRATCH]);
        let mut decoded = Zeroizing::new([0; JSON_SCRATCH]);
        let n = read(store, response, &mut input[..])?;
        let offer = es9::offer(
            &input[..n],
            &self.transaction[..self.transaction_len],
            &mut decoded[..],
        )?;
        let mut command = Zeroizing::new([0; es10::MAX_AUTH]);
        // Reject missing/invalid confirmation without consuming the transport
        // or spending an eUICC attempt, so the trusted UI can correct input.
        offer.prepare.encode(
            &self.transaction[..self.transaction_len],
            confirmation,
            &mut command[..],
        )?;
        let result = (|| {
            let ex = Executor::prepare_download(
                self.apdu.take().ok_or(Error::Stale)?,
                store,
                self.operations.0[4],
                admission,
                self.eid,
                self.channel,
                &self.transaction[..self.transaction_len],
                &offer.prepare,
                confirmation,
                &mut command[..],
            )?;
            self.executor = Some(ex);
            self.commit(store, Stage::Prepare)?;
            self.executor.as_mut().ok_or(Error::Invalid)?.begin(
                store,
                admission,
                now,
                self.deadline,
            )?;
            self.current = None;
            store.discard(id)
        })();
        if result.is_err() {
            self.cancel();
            let _ = self.commit(store, Stage::Unknown);
        }
        result
    }
    pub fn revoke<S: Store>(&mut self, store: &mut S) -> Result<(), Error> {
        self.cancel();
        if self.stage == Stage::Complete {
            return Ok(());
        }
        self.commit(store, Stage::Unknown)
    }
    fn cancel(&mut self) {
        if let Some(ticket) = self.ticket.take() {
            self.remote.cancel(ticket);
        }
        if let Some(ex) = self.executor.as_mut() {
            ex.cancel();
        }
        self.info.zeroize();
        self.challenge.zeroize();
    }
}
impl<A: ApduTransport, H: Remote> Drop for Download<A, H> {
    fn drop(&mut self) {
        self.cancel();
        self.device.zeroize();
        self.stable.zeroize();
        self.modem.zeroize();
        self.eid.zeroize();
        self.transaction.zeroize();
    }
}

/// Recover durable outcome and retained blobs. Nonterminal workflows need
/// explicit reconciliation/cancellation on the same eUICC; no network or APDU
/// side effect occurs here, even if the last checkpoint preceded a crash.
pub struct Recovery {
    pub stage: Stage,
    pub operation: u64,
    pub revision: u64,
    pub transaction: [u8; 16],
    pub transaction_len: usize,
    pub retained: [Option<Blob>; 2],
}
impl Recovery {
    pub fn restore(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() < 201
            || bytes.len() > 289
            || &bytes[..4] != b"RSD2"
            || !(1..=12).contains(&bytes[4])
            || bytes[5] > 16
        {
            return Err(Error::Invalid);
        }
        let operation = u64::from_be_bytes(bytes[118..126].try_into().map_err(|_| Error::Invalid)?);
        let revision = u64::from_be_bytes(bytes[110..118].try_into().map_err(|_| Error::Invalid)?);
        if operation == 0 || revision == 0 {
            return Err(Error::Invalid);
        }
        let mut pos = 174;
        let mut retained = [None, None];
        for slot in &mut retained {
            let present = *bytes.get(pos).ok_or(Error::Bounds)?;
            pos += 1;
            match present {
                0 => {}
                1 => {
                    let b = bytes.get(pos..pos + 44).ok_or(Error::Bounds)?;
                    *slot = Some(Blob {
                        id: BlobId(u64::from_be_bytes(
                            b[..8].try_into().map_err(|_| Error::Invalid)?,
                        )),
                        length: u32::from_be_bytes(
                            b[8..12].try_into().map_err(|_| Error::Invalid)?,
                        ),
                        sha256: b[12..].try_into().map_err(|_| Error::Invalid)?,
                    });
                    pos += 44;
                }
                _ => return Err(Error::Invalid),
            }
        }
        if pos + 25 != bytes.len() || bytes[pos] > 1 {
            return Err(Error::Invalid);
        }
        let stage = if bytes[4] == 9 {
            if retained[0].is_none() {
                return Err(Error::Invalid);
            }
            Stage::Complete
        } else {
            Stage::Unknown
        };
        Ok(Self {
            stage,
            operation,
            revision,
            transaction: bytes[6..22].try_into().map_err(|_| Error::Invalid)?,
            transaction_len: bytes[5] as usize,
            retained,
        })
    }
}
impl Drop for Recovery {
    fn drop(&mut self) {
        self.transaction.zeroize();
    }
}
