//! Trusted supervisor composition. Platform is a short-lived wrapper around
//! policy, Runtime and the one network owner; it is not a BSP implementation.
//! Hardware-facing Device below contains no UI, policy or vault operation.
use super::{
    ActivationCode,
    download::{Download, Operations, Stage as DownloadStage},
    es10,
    lpa::{self, Executor},
    maintenance::{CancelReason, Maintenance, State as MaintenanceState},
};
use super::{
    download::Remote,
    es10::Iccid,
    lpa::{ApduTransport, Reply, Ticket},
};
use crate::{
    Error, Text,
    carrier::{
        Admission, ApduSession, EuiccAdmission, EuiccIdentity, Profile, RouteChoice, WifiSelection,
    },
};
use crate::{
    carrier::EuiccAuthority,
    private_io::{Blob, BlobId, CHECKPOINT_BYTES, Store},
};
use gen_app_contract::connectivity::esim as view;
use gen_app_contract::connectivity::{self, Failure, Request, SecretInput};
use zeroize::{Zeroize, Zeroizing};

pub struct ObservedProfile {
    pub id: u64,
    pub iccid: Iccid,
    pub name: Text<64>,
    pub enabled: bool,
}
pub struct ObservedCard {
    pub id: u64,
    pub identity: EuiccIdentity,
    pub profiles: [Option<ObservedProfile>; 8],
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Capabilities {
    pub install: bool,
    pub manage: bool,
}
impl Capabilities {
    pub const NONE: Self = Self {
        install: false,
        manage: false,
    };
}
/// Cached physical facts and exclusive channel acquisition. Observations must
/// come from the actual selected eUICC; Empty requires real profile enumeration.
/// poll is bounded/nonblocking and is scheduled only by the service worker.
pub trait Device {
    type Apdu: ApduTransport;
    fn poll(&mut self) -> Result<(), Error>;
    fn observe(&mut self, index: usize) -> Result<Option<ObservedCard>, Error>;
    fn open(&mut self, session: ApduSession) -> Result<Self::Apdu, Error>;
    /// Immediate local fence and erasure of cached private observations. No
    /// blocking I/O: the next worker poll may perform physical cleanup. A new
    /// observation must use a fresh channel epoch after this fence.
    fn revoke(&mut self);
    fn capabilities(&self, _euicc: u64) -> Capabilities {
        Capabilities::NONE
    }
    fn device_info(&self, _euicc: u64, _output: &mut [u8]) -> Result<usize, Error> {
        Err(Error::Unavailable)
    }
}
pub trait DevicePlatform {
    type Euicc: Device;
    /// Create the sole device/channel owner. Private EID/profile discovery must
    /// wait for the supervisor to admit and call Device::poll after OS unlock.
    fn init_euicc() -> Result<Self::Euicc, Error>;
}
pub struct Unavailable;
pub struct UnavailableApdu;
impl ApduTransport for UnavailableApdu {
    fn begin(&mut self, _: Ticket, _: &crate::uicc::Apdu, _: u64) -> Result<(), Error> {
        Err(Error::Unavailable)
    }
    fn poll(&mut self, _: &mut [u8]) -> Result<Option<Reply>, Error> {
        Err(Error::Unavailable)
    }
    fn cancel(&mut self, _: Ticket) {}
}
impl Device for Unavailable {
    type Apdu = UnavailableApdu;
    fn poll(&mut self) -> Result<(), Error> {
        Err(Error::Unavailable)
    }
    fn observe(&mut self, _: usize) -> Result<Option<ObservedCard>, Error> {
        Ok(None)
    }
    fn open(&mut self, _: ApduSession) -> Result<Self::Apdu, Error> {
        Err(Error::Unavailable)
    }
    fn revoke(&mut self) {}
}
// Fixed service scratch, including erasable PAP/CHAP credentials. Keeping the
// bounded cellular arm inline avoids allocation at every authority refresh.
#[allow(clippy::large_enum_variant)]
pub enum OwnedRoute {
    Cellular {
        profile: Profile,
        admission: Admission,
    },
    Wifi(WifiSelection),
}
impl OwnedRoute {
    pub fn choice(&self) -> RouteChoice<'_> {
        match self {
            Self::Cellular { profile, admission } => RouteChoice::Cellular { profile, admission },
            Self::Wifi(w) => RouteChoice::Wifi(*w),
        }
    }
}
/// All methods revalidate live supervisor state. catalog is a cached observed
/// projection; it must not advertise capabilities for an unavailable backend.
pub trait Platform {
    type Apdu: ApduTransport;
    type Remote: Remote;
    fn presentation_epoch(&self) -> u64;
    fn catalog(&mut self) -> Result<view::Snapshot, Error>;
    fn admission(&mut self, euicc: u64) -> Result<EuiccAdmission, Error>;
    fn route(&mut self, route: view::NetworkRoute) -> Result<OwnedRoute, Error>;
    fn device_info(&mut self, euicc: u64, output: &mut [u8]) -> Result<usize, Error>;
    fn open_apdu(&mut self, admission: &EuiccAdmission) -> Result<Self::Apdu, Error>;
    fn remote(&mut self) -> Result<Self::Remote, Error>;
    fn profile(&mut self, euicc: u64, profile: u64) -> Result<Iccid, Error>;
}

const WORK_MICROS: u64 = 300_000_000;
#[derive(Clone, Copy, Eq, PartialEq)]
enum Kind {
    Download,
    Management,
    Cancel,
    Notifications,
}
struct Meta {
    operation: u64,
    revision: u64,
    euicc: u64,
    route: view::NetworkRoute,
    protocol: u64,
    kind: Kind,
    phase: view::Phase,
    eid: [u8; 16],
    modem: [u8; 32],
    card: [u8; 32],
    port: crate::carrier::EuiccPort,
    transaction: [u8; 16],
    transaction_len: usize,
    host: Text<253>,
    management_done: bool,
    owned: [u64; 16],
    owned_len: usize,
    receipt: Option<Blob>,
}
fn phase_code(p: view::Phase) -> u8 {
    match p {
        view::Phase::ReadingCard => 1,
        view::Phase::Authenticating => 2,
        view::Phase::AwaitConsent => 3,
        view::Phase::Downloading => 4,
        view::Phase::Installing => 5,
        view::Phase::Notifying => 6,
        view::Phase::Complete => 7,
        view::Phase::Unknown => 8,
        view::Phase::Rejected => 9,
        view::Phase::Cancelling => 10,
        view::Phase::Reconciling => 11,
    }
}
fn phase_value(p: u8) -> Result<view::Phase, Error> {
    Ok(match p {
        1 => view::Phase::ReadingCard,
        2 => view::Phase::Authenticating,
        3 => view::Phase::AwaitConsent,
        4 => view::Phase::Downloading,
        5 => view::Phase::Installing,
        6 => view::Phase::Notifying,
        7 => view::Phase::Complete,
        8 => view::Phase::Unknown,
        9 => view::Phase::Rejected,
        10 => view::Phase::Cancelling,
        11 => view::Phase::Reconciling,
        _ => return Err(Error::Invalid),
    })
}
impl Meta {
    fn new(
        operation: u64,
        protocol: u64,
        euicc: u64,
        route: view::NetworkRoute,
        kind: Kind,
        admission: &EuiccAdmission,
        owned: &[u64],
    ) -> Result<Self, Error> {
        let mut ids = [0; 16];
        if owned.len() > 16 {
            return Err(Error::Bounds);
        }
        ids[..owned.len()].copy_from_slice(owned);
        Ok(Self {
            operation,
            revision: 0,
            euicc,
            route,
            protocol,
            kind,
            phase: view::Phase::ReadingCard,
            eid: *admission.eid(),
            modem: *admission.modem_identity(),
            card: *admission.stable_sim(),
            port: admission.session().port,
            transaction: [0; 16],
            transaction_len: 0,
            host: Text::new("")?,
            management_done: false,
            owned: ids,
            owned_len: owned.len(),
            receipt: None,
        })
    }
    fn admit(&self, a: &EuiccAdmission) -> Result<(), Error> {
        if a.eid() != &self.eid
            || a.modem_identity() != &self.modem
            || a.stable_sim() != &self.card
            || a.session().port != self.port
        {
            return Err(Error::Stale);
        }
        Ok(())
    }
    fn add(&mut self, id: u64) -> Result<(), Error> {
        if id == 0 || self.owned_len == 16 || self.owned[..self.owned_len].contains(&id) {
            return Err(Error::Exhausted);
        }
        self.owned[self.owned_len] = id;
        self.owned_len += 1;
        Ok(())
    }
    fn commit<S: Store>(&mut self, store: &mut S, phase: view::Phase) -> Result<(), Error> {
        let revision = self.revision.checked_add(1).ok_or(Error::Exhausted)?;
        let mut bytes = Zeroizing::new([0; 1024]);
        let mut p = 0;
        for field in [
            b"ESJ1".as_slice(),
            &self.operation.to_be_bytes(),
            &revision.to_be_bytes(),
            &self.euicc.to_be_bytes(),
            &self.route.id.to_be_bytes(),
            &self.route.generation.to_be_bytes(),
            &self.route.revision.to_be_bytes(),
            &self.protocol.to_be_bytes(),
            &[
                match self.kind {
                    Kind::Download => 1,
                    Kind::Management => 2,
                    Kind::Cancel => 3,
                    Kind::Notifications => 4,
                },
                phase_code(phase),
                u8::from(self.management_done),
                self.transaction_len as u8,
                self.owned_len as u8,
            ],
            &self.eid,
            &self.modem,
            &self.card,
            &[self.port.slot, self.port.port],
            &self.transaction,
        ] {
            bytes[p..p + field.len()].copy_from_slice(field);
            p += field.len();
        }
        for id in &self.owned[..self.owned_len] {
            bytes[p..p + 8].copy_from_slice(&id.to_be_bytes());
            p += 8;
        }
        let host = self.host.as_str().as_bytes();
        bytes[p..p + 2].copy_from_slice(&(host.len() as u16).to_be_bytes());
        p += 2;
        bytes[p..p + host.len()].copy_from_slice(host);
        p += host.len();
        bytes[p] = u8::from(self.receipt.is_some());
        p += 1;
        if let Some(b) = &self.receipt {
            for f in [
                &b.id.0.to_be_bytes()[..],
                &b.length.to_be_bytes(),
                &b.sha256,
            ] {
                bytes[p..p + f.len()].copy_from_slice(f);
                p += f.len();
            }
        }
        store.checkpoint(self.operation, revision, &bytes[..p])?;
        self.revision = revision;
        self.phase = phase;
        Ok(())
    }
    fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() < 174 || bytes.len() > 1024 || &bytes[..4] != b"ESJ1" {
            return Err(Error::Invalid);
        }
        let mut p = 4;
        fn take<'a>(b: &'a [u8], p: &mut usize, n: usize) -> Result<&'a [u8], Error> {
            let end = p.checked_add(n).ok_or(Error::Bounds)?;
            let x = b.get(*p..end).ok_or(Error::Bounds)?;
            *p = end;
            Ok(x)
        }
        fn u(b: &[u8], p: &mut usize) -> Result<u64, Error> {
            Ok(u64::from_be_bytes(
                take(b, p, 8)?.try_into().map_err(|_| Error::Invalid)?,
            ))
        }
        let operation = u(bytes, &mut p)?;
        let revision = u(bytes, &mut p)?;
        let euicc = u(bytes, &mut p)?;
        let route = view::NetworkRoute {
            id: u(bytes, &mut p)?,
            generation: u(bytes, &mut p)?,
            revision: u(bytes, &mut p)?,
        };
        let protocol = u(bytes, &mut p)?;
        let values = take(bytes, &mut p, 5)?;
        let kind = match values[0] {
            1 => Kind::Download,
            2 => Kind::Management,
            3 => Kind::Cancel,
            4 => Kind::Notifications,
            _ => return Err(Error::Invalid),
        };
        let phase = phase_value(values[1])?;
        let management_done = match values[2] {
            0 => false,
            1 => true,
            _ => return Err(Error::Invalid),
        };
        let transaction_len = values[3] as usize;
        let owned_len = values[4] as usize;
        if operation == 0
            || revision == 0
            || euicc == 0
            || protocol == 0
            || !route.valid()
            || transaction_len > 16
            || owned_len == 0
            || owned_len > 16
        {
            return Err(Error::Invalid);
        }
        let eid = take(bytes, &mut p, 16)?
            .try_into()
            .map_err(|_| Error::Invalid)?;
        let modem = take(bytes, &mut p, 32)?
            .try_into()
            .map_err(|_| Error::Invalid)?;
        let card = take(bytes, &mut p, 32)?
            .try_into()
            .map_err(|_| Error::Invalid)?;
        let port = take(bytes, &mut p, 2)?;
        let port = crate::carrier::EuiccPort {
            slot: port[0],
            port: port[1],
        };
        let transaction = take(bytes, &mut p, 16)?
            .try_into()
            .map_err(|_| Error::Invalid)?;
        let mut owned = [0; 16];
        for i in 0..owned_len {
            let id = u(bytes, &mut p)?;
            if id == 0 || owned[..i].contains(&id) {
                return Err(Error::Invalid);
            }
            owned[i] = id;
        }
        if !owned[..owned_len].contains(&operation) || !owned[..owned_len].contains(&protocol) {
            return Err(Error::Invalid);
        }
        let len = u16::from_be_bytes(
            take(bytes, &mut p, 2)?
                .try_into()
                .map_err(|_| Error::Invalid)?,
        ) as usize;
        let host = Text::new(
            core::str::from_utf8(take(bytes, &mut p, len)?).map_err(|_| Error::Invalid)?,
        )?;
        let present = take(bytes, &mut p, 1)?[0];
        let receipt = match present {
            0 => None,
            1 => {
                let id = BlobId(u(bytes, &mut p)?);
                let length = u32::from_be_bytes(
                    take(bytes, &mut p, 4)?
                        .try_into()
                        .map_err(|_| Error::Invalid)?,
                );
                let sha256 = take(bytes, &mut p, 32)?
                    .try_into()
                    .map_err(|_| Error::Invalid)?;
                if id.0 == 0 || length == 0 {
                    return Err(Error::Invalid);
                }
                Some(Blob { id, length, sha256 })
            }
            _ => return Err(Error::Invalid),
        };
        if p != bytes.len() || eid == [0; 16] || modem == [0; 32] || card == [0; 32] {
            return Err(Error::Invalid);
        }
        Ok(Self {
            operation,
            revision,
            euicc,
            route,
            protocol,
            kind,
            phase,
            eid,
            modem,
            card,
            port,
            transaction,
            transaction_len,
            host,
            management_done,
            owned,
            owned_len,
            receipt,
        })
    }
}
impl Drop for Meta {
    fn drop(&mut self) {
        self.eid.zeroize();
        self.modem.zeroize();
        self.card.zeroize();
        self.transaction.zeroize();
    }
}
// One fixed-capacity background owner, not an allocation per poll.
#[allow(clippy::large_enum_variant)]
enum Job<A: ApduTransport, H: Remote> {
    Download(Download<A, H>),
    Management(Executor<A>),
    Maintenance(Maintenance<A, H>),
}
pub struct Service<A: ApduTransport, H: Remote> {
    job: Option<Job<A, H>>,
    meta: Option<Meta>,
    resume: Option<u64>,
    snapshot: view::Snapshot,
}
impl<A: ApduTransport, H: Remote> Default for Service<A, H> {
    fn default() -> Self {
        Self {
            job: None,
            meta: None,
            resume: None,
            snapshot: view::Snapshot::default(),
        }
    }
}
fn failure(error: Error) -> Failure {
    match error {
        Error::Locked | Error::Forbidden | Error::SimLocked => Failure::Denied,
        Error::Stale => Failure::Stale,
        Error::Busy => Failure::Busy,
        Error::Bounds | Error::Exhausted => Failure::Capacity,
        Error::Timeout => Failure::Timeout,
        Error::Unavailable => Failure::Unavailable,
        Error::Unsupported => Failure::Unsupported,
        Error::OutcomeUnknown => Failure::Transport,
        _ => Failure::Invalid,
    }
}
impl<A: ApduTransport, H: Remote> Service<A, H> {
    pub fn snapshot(&self) -> &view::Snapshot {
        &self.snapshot
    }
    pub fn restore<S: Store>(&mut self, store: &mut S, operation: u64) -> Result<(), Error> {
        if self.job.is_some() {
            return Err(Error::Busy);
        }
        let mut bytes = Zeroizing::new([0; CHECKPOINT_BYTES]);
        let (revision, n) = store
            .read_checkpoint(operation, &mut bytes[..])?
            .ok_or(Error::Stale)?;
        let mut meta = Meta::decode(&bytes[..n])?;
        if meta.operation != operation || meta.revision != revision {
            return Err(Error::Stale);
        }
        if !meta.phase.terminal() {
            meta.commit(store, view::Phase::Unknown)?;
        }
        self.meta = Some(meta);
        self.resume = None;
        Ok(())
    }
    fn publish(&mut self) {
        self.snapshot.pending = None;
        if let Some(m) = &self.meta
            && self
                .snapshot
                .cards
                .iter()
                .flatten()
                .any(|c| c.id == m.euicc)
        {
            let can_cancel = m.kind == Kind::Download
                && m.phase == view::Phase::AwaitConsent
                && m.transaction_len != 0;
            let can_recover = m.phase == view::Phase::Unknown
                && (m.kind == Kind::Management
                    || m.transaction_len != 0
                    || m.management_done
                    || m.kind == Kind::Notifications);
            self.snapshot.pending = Some(view::Pending {
                operation: m.operation,
                revision: m.revision,
                euicc: m.euicc,
                phase: m.phase,
                can_cancel,
                can_recover,
            });
            self.snapshot.revision = self.snapshot.revision.max(m.revision);
        }
        if self
            .snapshot
            .pending
            .is_none_or(|p| p.phase != view::Phase::AwaitConsent)
        {
            self.snapshot.offer = None;
        }
    }
    fn dispose_terminal<S: Store>(&mut self, store: &mut S) -> Result<(), Error> {
        self.compact_terminal(store)?;
        if let Some(m) = &self.meta {
            if !matches!(m.phase, view::Phase::Complete | view::Phase::Rejected) {
                return Err(Error::Busy);
            }
            for id in &m.owned[..m.owned_len] {
                match store.retire_checkpoint(*id) {
                    Ok(()) | Err(Error::Stale) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        self.meta = None;
        self.job = None;
        Ok(())
    }
    /// A terminal coordinator is sufficient durable evidence. Release all
    /// protocol payloads and unused reserved slots immediately so MMS/RSP share
    /// the finite store without waiting for another user command. Retire before
    /// trimming the list: interruption leaves a journal able to finish cleanup.
    fn compact_terminal<S: Store>(&mut self, store: &mut S) -> Result<(), Error> {
        let Some(m) = self.meta.as_mut() else {
            return Ok(());
        };
        if !matches!(m.phase, view::Phase::Complete | view::Phase::Rejected) || m.owned_len == 1 {
            return Ok(());
        }
        Self::release_payloads(store, m, false)?;
        let mut bytes = Zeroizing::new([0; CHECKPOINT_BYTES]);
        // Maintenance children remain reachable through their authenticated
        // parent even if the process stopped between an APDU and its next poll.
        for id in &m.owned[..m.owned_len] {
            if let Some((_, n)) = store.read_checkpoint(*id, &mut bytes[..])?
                && bytes[..n].starts_with(b"RSM2")
                && let Some(child) = super::maintenance::retained(&bytes[..n])?.child
            {
                if m.owned[..m.owned_len].contains(&child) {
                    return Err(Error::Invalid);
                }
                match store.retire_checkpoint(child) {
                    Ok(()) | Err(Error::Stale) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        for id in &m.owned[..m.owned_len] {
            if *id != m.operation {
                match store.retire_checkpoint(*id) {
                    Ok(()) | Err(Error::Stale) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        m.owned.fill(0);
        m.owned[0] = m.operation;
        m.owned_len = 1;
        m.protocol = m.operation;
        m.receipt = None;
        m.commit(store, m.phase)
    }
    /// Only references from this coordinator's authenticated journals are
    /// eligible. Parse every record before deleting anything. Unknown requests
    /// are discarded only after an explicit Recover has chosen never to replay
    /// their mutation; signed installation receipts are retained for evidence.
    fn release_payloads<S: Store>(
        store: &mut S,
        m: &mut Meta,
        preserve_receipt: bool,
    ) -> Result<(), Error> {
        let mut ids = [None; 32];
        let mut count = 0;
        let mut bytes = Zeroizing::new([0; CHECKPOINT_BYTES]);
        for operation in &m.owned[..m.owned_len] {
            if *operation == m.operation {
                continue;
            }
            let Some((_, n)) = store.read_checkpoint(*operation, &mut bytes[..])? else {
                continue;
            };
            let mut references = [None, None, None, None];
            match bytes[..n].get(..4) {
                Some(b"RSP2") => {
                    let record = lpa::Record::restore(&bytes[..n])?;
                    references[0] = Some(record.request().clone());
                    references[1] = record.result().cloned();
                    if preserve_receipt
                        && record.action() == lpa::Action::Install
                        && record.state() == lpa::State::Completed
                        && m.transaction_len != 0
                        && let Some(result) = record.result()
                    {
                        let mut receipt = Zeroizing::new([0; es10::MAX_AUTH]);
                        if let Ok(n) = super::download::read(store, result, &mut receipt[..])
                            && lpa::installation_result(
                                &receipt[..n],
                                &m.transaction[..m.transaction_len],
                            )
                            .is_ok()
                        {
                            m.receipt = Some(result.clone());
                        }
                    }
                }
                Some(b"RSD2") => {
                    let recovery = super::download::Recovery::restore(&bytes[..n])?;
                    references[..2].clone_from_slice(&recovery.retained);
                }
                Some(b"RSM2") => {
                    let retained = super::maintenance::retained(&bytes[..n])?;
                    references[..2].clone_from_slice(&retained.blobs);
                    if let Some(child) = retained.child {
                        if m.owned[..m.owned_len].contains(&child) {
                            return Err(Error::Invalid);
                        }
                        if let Some((_, n)) = store.read_checkpoint(child, &mut bytes[..])? {
                            let record = lpa::Record::restore(&bytes[..n])?;
                            if record.operation() != child
                                || !matches!(
                                    record.action(),
                                    lpa::Action::ListNotifications
                                        | lpa::Action::RetrieveNotification
                                        | lpa::Action::NotificationSent
                                        | lpa::Action::CancelSession
                                )
                            {
                                return Err(Error::Invalid);
                            }
                            references[2] = Some(record.request().clone());
                            references[3] = record.result().cloned();
                        }
                    }
                }
                _ => return Err(Error::Unsupported),
            }
            for blob in references.into_iter().flatten() {
                if !ids[..count].contains(&Some(blob.id)) {
                    if count == ids.len() {
                        return Err(Error::Bounds);
                    }
                    ids[count] = Some(blob.id);
                    count += 1;
                }
            }
        }
        if preserve_receipt {
            m.commit(store, view::Phase::Reconciling)?;
        }
        for id in ids[..count].iter().flatten() {
            if !preserve_receipt || m.receipt.as_ref().is_none_or(|b| b.id != *id) {
                store.discard(*id)?;
            }
        }
        Ok(())
    }
    pub fn act<P: Platform<Apdu = A, Remote = H>, S: Store>(
        &mut self,
        platform: &mut P,
        store: &mut S,
        request: Request,
        secret: Option<&SecretInput>,
        now: u64,
    ) -> Result<u64, Error> {
        let catalog = platform.catalog()?;
        if !catalog.allowed {
            return Err(Error::Forbidden);
        }
        if request.id == 0
            || request.epoch != platform.presentation_epoch()
            || request.generation != catalog.generation
        {
            return Err(Error::Stale);
        }
        let connectivity::Command::Esim(command) = request.command else {
            return Err(Error::Unsupported);
        };
        self.snapshot = catalog;
        let deadline = now.checked_add(WORK_MICROS).ok_or(Error::Exhausted)?;
        let result = (|| match command {
            view::Command::Start { euicc, route } => {
                if !self
                    .snapshot
                    .cards
                    .iter()
                    .flatten()
                    .any(|c| c.id == euicc && c.can_install)
                {
                    return Err(Error::Unavailable);
                }
                let secret = secret
                    .filter(|s| matches!(s, SecretInput::EsimActivation(_)))
                    .ok_or(Error::Invalid)?;
                let activation = ActivationCode::parse(secret.secret())?;
                let admission = platform.admission(euicc)?;
                let selected = platform.route(route)?;
                let mut device = Zeroizing::new([0; 128]);
                let n = platform.device_info(euicc, &mut device[..])?;
                if n > device.len() {
                    return Err(Error::Bounds);
                }
                es10::validate_device_info(&device[..n])?;
                self.dispose_terminal(store)?;
                let ids = store.reserve_operations::<8>()?;
                let mut meta = Meta::new(
                    ids[0],
                    ids[1],
                    euicc,
                    route,
                    Kind::Download,
                    &admission,
                    &ids,
                )?;
                meta.host = Text::new(activation.server())?;
                meta.commit(store, view::Phase::ReadingCard)?;
                self.meta = Some(meta);
                let owner = Download::start(
                    platform.open_apdu(&admission)?,
                    platform.remote()?,
                    store,
                    Operations(ids[1..].try_into().map_err(|_| Error::Invalid)?),
                    &admission,
                    selected.choice(),
                    *admission.eid(),
                    admission.session().channel,
                    activation,
                    &device[..n],
                    now,
                    deadline,
                )?;
                self.job = Some(Job::Download(owner));
                Ok(ids[0])
            }
            view::Command::Consent {
                operation,
                revision,
                accepted,
            } => {
                self.match_request(operation, revision)?;
                if !accepted {
                    return self.cancel_current(platform, store, now, deadline);
                }
                let m = self.meta.as_ref().ok_or(Error::Stale)?;
                if m.phase != view::Phase::AwaitConsent {
                    return Err(Error::Busy);
                }
                let admission = platform.admission(m.euicc)?;
                m.admit(&admission)?;
                let route = platform.route(m.route)?;
                let Some(Job::Download(owner)) = self.job.as_mut() else {
                    return Err(Error::Stale);
                };
                let confirmation = secret
                    .map(SecretInput::confirmation)
                    .filter(|s| !s.is_empty());
                owner.confirm(store, &admission, route.choice(), confirmation, now)?;
                self.meta
                    .as_mut()
                    .ok_or(Error::Stale)?
                    .commit(store, view::Phase::Downloading)?;
                Ok(operation)
            }
            view::Command::Cancel {
                operation,
                revision,
            } => {
                self.match_request(operation, revision)?;
                self.cancel_current(platform, store, now, deadline)
            }
            view::Command::Manage {
                euicc,
                profile,
                action,
                route,
            } => {
                if !self
                    .snapshot
                    .cards
                    .iter()
                    .flatten()
                    .any(|c| c.id == euicc && c.can_manage)
                    || !self
                        .snapshot
                        .profiles
                        .iter()
                        .flatten()
                        .any(|p| p.id == profile && p.euicc == euicc)
                {
                    return Err(Error::Unavailable);
                }
                let admission = platform.admission(euicc)?;
                platform.route(route)?;
                let iccid = platform.profile(euicc, profile)?;
                self.dispose_terminal(store)?;
                let ids = store.reserve_operations::<2>()?;
                let mut meta = Meta::new(
                    ids[0],
                    ids[1],
                    euicc,
                    route,
                    Kind::Management,
                    &admission,
                    &ids,
                )?;
                meta.commit(store, view::Phase::ReadingCard)?;
                self.meta = Some(meta);
                let action = match action {
                    view::Management::Enable => es10::Management::Enable,
                    view::Management::Disable => es10::Management::Disable,
                    view::Management::Delete => es10::Management::Delete,
                };
                let mut owner = Executor::management(
                    platform.open_apdu(&admission)?,
                    store,
                    ids[1],
                    &admission,
                    *admission.eid(),
                    admission.session().channel,
                    action,
                    &iccid,
                )?;
                owner.begin(store, &admission, now, deadline)?;
                self.job = Some(Job::Management(owner));
                Ok(ids[0])
            }
            view::Command::Recover {
                operation,
                revision,
                route,
            } => {
                self.match_request(operation, revision)?;
                let m = self.meta.as_mut().ok_or(Error::Stale)?;
                if m.phase != view::Phase::Unknown {
                    return Err(Error::Busy);
                }
                let admission = platform.admission(m.euicc)?;
                m.admit(&admission)?;
                let selected = platform.route(route)?;
                m.route = route;
                self.job = None;
                let mut management_record = None;
                if m.kind == Kind::Management && !m.management_done {
                    let mut bytes = Zeroizing::new([0; CHECKPOINT_BYTES]);
                    let (_, n) = store
                        .read_checkpoint(m.protocol, &mut bytes[..])?
                        .ok_or(Error::Stale)?;
                    let record = lpa::Record::restore(&bytes[..n])?;
                    if !matches!(
                        record.action(),
                        lpa::Action::Enable | lpa::Action::Disable | lpa::Action::Delete
                    ) {
                        return Err(Error::Invalid);
                    }
                    if record.state() == lpa::State::Completed {
                        // Power loss between the executor's durable result and
                        // the coordinator commit does not erase that result.
                        m.management_done = true;
                        m.commit(store, view::Phase::Reconciling)?;
                    } else {
                        management_record = Some(record);
                    }
                }
                if let Some(record) = management_record {
                    let mut owner = Executor::reconcile(
                        platform.open_apdu(&admission)?,
                        store,
                        record,
                        &admission,
                        admission.session().channel,
                    )?;
                    m.commit(store, view::Phase::Reconciling)?;
                    owner.begin(store, &admission, now, deadline)?;
                    self.job = Some(Job::Management(owner));
                } else {
                    if m.transaction_len == 0 && !m.management_done && m.kind != Kind::Notifications
                    {
                        return Err(Error::Unavailable);
                    }
                    Self::release_payloads(store, m, true)?;
                    if m.owned_len == m.owned.len() {
                        return Err(Error::Exhausted);
                    }
                    let [id] = store.reserve_operations()?;
                    m.add(id)?;
                    m.protocol = id;
                    m.kind = Kind::Notifications;
                    m.commit(store, view::Phase::Reconciling)?;
                    let owner = Maintenance::notifications(
                        platform.open_apdu(&admission)?,
                        platform.remote()?,
                        store,
                        id,
                        &admission,
                        selected.choice(),
                        if m.receipt.is_some() {
                            &[]
                        } else {
                            &m.transaction[..m.transaction_len]
                        },
                        m.host.as_str(),
                        now,
                        deadline,
                    )?;
                    self.job = Some(Job::Maintenance(owner));
                }
                Ok(operation)
            }
        })();
        if let Err(error) = result {
            self.snapshot.error = Some(failure(error));
            if self.meta.as_ref().is_some_and(|m| !m.phase.terminal())
                && self.job.is_none()
                && let Some(m) = self.meta.as_mut()
            {
                let phase = if m.phase == view::Phase::ReadingCard {
                    view::Phase::Rejected
                } else {
                    view::Phase::Unknown
                };
                let _ = m.commit(store, phase);
                m.phase = phase;
            }
        }
        if let Some(Job::Download(owner)) = self.job.as_ref()
            && owner.offer().is_some()
        {
            self.snapshot.offer = owner.offer_summary(store).ok();
        }
        if result.is_ok() {
            // Cleanup failure cannot turn a committed completed operation into
            // an ambiguous mutation. Preserve the fact and report the failure.
            if let Err(error) = self.compact_terminal(store) {
                self.snapshot.error = Some(failure(error));
            }
        }
        self.publish();
        result
    }
    fn match_request(&self, operation: u64, revision: u64) -> Result<(), Error> {
        if self
            .meta
            .as_ref()
            .is_none_or(|m| m.operation != operation || m.revision != revision)
        {
            Err(Error::Stale)
        } else {
            Ok(())
        }
    }
    fn cancel_current<P: Platform<Apdu = A, Remote = H>, S: Store>(
        &mut self,
        platform: &mut P,
        store: &mut S,
        now: u64,
        deadline: u64,
    ) -> Result<u64, Error> {
        let m = self.meta.as_mut().ok_or(Error::Stale)?;
        if m.kind != Kind::Download
            || m.phase != view::Phase::AwaitConsent
            || m.transaction_len == 0
        {
            return Err(Error::Busy);
        }
        let admission = platform.admission(m.euicc)?;
        m.admit(&admission)?;
        let route = platform.route(m.route)?;
        if m.owned_len == m.owned.len() {
            return Err(Error::Exhausted);
        }
        let [id] = store.reserve_operations()?;
        m.add(id)?;
        m.protocol = id;
        m.kind = Kind::Cancel;
        m.commit(store, view::Phase::Cancelling)?;
        let offer = match self.job.as_ref() {
            Some(Job::Download(d)) => d.offer().cloned(),
            _ => None,
        };
        self.job = None;
        if let Some(blob) = offer {
            store.discard(blob.id)?;
        }
        let owner = Maintenance::cancel(
            platform.open_apdu(&admission)?,
            platform.remote()?,
            store,
            id,
            &admission,
            route.choice(),
            &m.transaction[..m.transaction_len],
            m.host.as_str(),
            CancelReason::UserRejected,
            now,
            deadline,
        )?;
        self.job = Some(Job::Maintenance(owner));
        Ok(m.operation)
    }
    pub fn poll<P: Platform<Apdu = A, Remote = H>, S: Store>(
        &mut self,
        platform: &mut P,
        store: &mut S,
        now: u64,
    ) -> Result<(), Error> {
        let catalog = match platform.catalog() {
            Ok(value) => value,
            Err(error) => {
                self.revoke_local();
                return Err(error);
            }
        };
        if !catalog.allowed {
            self.revoke_local();
            return Ok(());
        }
        self.snapshot = catalog;
        if let Some(op) = self.resume {
            self.restore(store, op)?;
        }
        let result = (|| {
            let Some(m) = self.meta.as_mut() else {
                return Ok(());
            };
            if self.job.is_none()
                && matches!(m.phase, view::Phase::Complete | view::Phase::Rejected)
            {
                return Ok(());
            }
            let admission = platform.admission(m.euicc)?;
            m.admit(&admission)?;
            if self.job.is_none() {
                return Ok(());
            }
            let route = platform.route(m.route)?;
            let mut changed = false;
            let next = match self.job.as_mut().ok_or(Error::Stale)? {
                Job::Download(d) => {
                    let stage = d.progress(store, &admission, route.choice(), now)?;
                    let tx = d.transaction();
                    if tx.len() > 16 {
                        return Err(Error::Bounds);
                    }
                    changed =
                        m.transaction_len != tx.len() || &m.transaction[..m.transaction_len] != tx;
                    m.transaction[..tx.len()].copy_from_slice(tx);
                    m.transaction_len = tx.len();
                    match stage {
                        DownloadStage::Info | DownloadStage::Challenge => view::Phase::ReadingCard,
                        DownloadStage::Initiate | DownloadStage::Authenticate => {
                            view::Phase::Authenticating
                        }
                        DownloadStage::AwaitConsent if d.offer().is_none() => {
                            view::Phase::Authenticating
                        }
                        DownloadStage::AwaitConsent => {
                            self.snapshot.offer = Some(d.offer_summary(store)?);
                            view::Phase::AwaitConsent
                        }
                        DownloadStage::Prepare | DownloadStage::Package => view::Phase::Downloading,
                        DownloadStage::Install => view::Phase::Installing,
                        DownloadStage::Notify | DownloadStage::NotificationRemoval => {
                            view::Phase::Notifying
                        }
                        DownloadStage::Complete => {
                            m.receipt = d.receipt().cloned();
                            view::Phase::Complete
                        }
                        DownloadStage::Unknown => view::Phase::Unknown,
                    }
                }
                Job::Management(ex) => match ex.progress(store, &admission, now)? {
                    lpa::State::Completed => {
                        m.management_done = true;
                        m.commit(store, view::Phase::Notifying)?;
                        let request = ex.record().request().id;
                        let response = ex.record().result().cloned().ok_or(Error::Invalid)?;
                        self.job = None;
                        store.discard(request)?;
                        store.discard(response.id)?;
                        if m.owned_len == m.owned.len() {
                            return Err(Error::Exhausted);
                        }
                        let [id] = store.reserve_operations()?;
                        m.add(id)?;
                        m.protocol = id;
                        m.commit(store, view::Phase::Notifying)?;
                        let deadline = now.checked_add(WORK_MICROS).ok_or(Error::Exhausted)?;
                        let owner = Maintenance::notifications(
                            platform.open_apdu(&admission)?,
                            platform.remote()?,
                            store,
                            id,
                            &admission,
                            route.choice(),
                            &[],
                            "",
                            now,
                            deadline,
                        )?;
                        self.job = Some(Job::Maintenance(owner));
                        view::Phase::Notifying
                    }
                    lpa::State::Rejected => view::Phase::Rejected,
                    lpa::State::Unknown => view::Phase::Unknown,
                    _ => m.phase,
                },
                Job::Maintenance(owner) => {
                    match owner.progress(store, &admission, route.choice(), now)? {
                        MaintenanceState::Completed => {
                            if let Some(receipt) = owner.receipt() {
                                m.receipt = Some(receipt.clone());
                            }
                            view::Phase::Complete
                        }
                        MaintenanceState::Cancelled => view::Phase::Rejected,
                        MaintenanceState::Unknown => view::Phase::Unknown,
                        MaintenanceState::Sending | MaintenanceState::Removing
                            if m.kind != Kind::Cancel =>
                        {
                            view::Phase::Notifying
                        }
                        _ => {
                            if m.kind == Kind::Cancel {
                                view::Phase::Cancelling
                            } else {
                                view::Phase::Reconciling
                            }
                        }
                    }
                }
            };
            if next != m.phase
                || changed
                || next == view::Phase::AwaitConsent
                    && self.snapshot.offer.is_some()
                    && m.revision == 0
            {
                m.commit(store, next)?;
            }
            if next.terminal() {
                self.job = None;
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.job = None;
            if let Some(m) = self.meta.as_mut() {
                let _ = m.commit(store, view::Phase::Unknown);
                // Failed durability never leaves a live-looking local phase.
                // Its checkpoint remains conservative on the next restore.
                m.phase = view::Phase::Unknown;
            }
            self.snapshot.offer = None;
            self.snapshot.error = Some(failure(error));
        }
        if result.is_ok()
            && let Err(error) = self.compact_terminal(store)
        {
            self.snapshot.error = Some(failure(error));
        }
        self.publish();
        result
    }
    /// Immediate local revocation, no storage I/O. It can be used when the vault
    /// has already disappeared; only the opaque coordinator ID survives in RAM.
    pub fn revoke_local(&mut self) {
        self.job = None;
        if let Some(m) = self.meta.take() {
            self.resume = Some(m.operation);
        }
        self.snapshot = view::Snapshot::default();
    }
    /// Background-only durable lock. Transport is fenced before the checkpoint;
    /// failure to write never delays local erasure or restores authority.
    pub fn lock<S: Store>(&mut self, store: &mut S) -> Result<(), Error> {
        self.job = None;
        let result = if let Some(m) = self.meta.as_mut() {
            if !m.phase.terminal() {
                m.commit(store, view::Phase::Unknown)
            } else {
                Ok(())
            }
        } else {
            Ok(())
        };
        self.revoke_local();
        result
    }
}
