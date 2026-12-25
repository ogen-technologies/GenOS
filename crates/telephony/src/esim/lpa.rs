//! Durable eUICC execution owner. SELECT, EID verification, segmented STORE
//! DATA and GET RESPONSE share one exclusive, correlated logical channel.
//! An APDU timeout/power loss never retries a profile mutation automatically.
use super::{
    TlvReader,
    es10::{self, Iccid, Management, PackagePlan, Segment},
};
use crate::{
    Error,
    carrier::{ApduSession, Binding, EuiccAuthority, EuiccPort},
    private_io::{Blob, BlobId, CHUNK_BYTES, Store},
    uicc::{self, Apdu},
};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
    pub operation: u64,
    pub sequence: u64,
    pub binding: Binding,
    pub channel: u8,
    pub session: Option<ApduSession>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Reply {
    pub ticket: Ticket,
    pub length: usize,
}
/// Bound by the BSP to the actual eUICC slot/port and an exclusive logical
/// channel. A cancelled/closed channel may not deliver results to a new ticket.
pub trait ApduTransport {
    fn begin(&mut self, ticket: Ticket, command: &Apdu, deadline: u64) -> Result<(), Error>;
    fn poll(&mut self, output: &mut [u8]) -> Result<Option<Reply>, Error>;
    fn cancel(&mut self, ticket: Ticket);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum State {
    Prepared = 1,
    Armed = 2,
    Completed = 3,
    Rejected = 4,
    Unknown = 5,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Action {
    Enable = 1,
    Disable = 2,
    Delete = 3,
    Authenticate = 4,
    PrepareDownload = 5,
    Install = 6,
    Info = 7,
    Challenge = 8,
    NotificationSent = 9,
    ListNotifications = 10,
    RetrieveNotification = 11,
    CancelSession = 12,
}
impl Action {
    fn tag(self) -> u32 {
        match self {
            Self::Enable => 0xbf31,
            Self::Disable => 0xbf32,
            Self::Delete => 0xbf33,
            Self::Authenticate => 0xbf38,
            Self::PrepareDownload => 0xbf21,
            Self::Install => 0xbf36,
            Self::Info => 0xbf20,
            Self::Challenge => 0xbf2e,
            Self::NotificationSent => 0xbf30,
            Self::ListNotifications => 0xbf28,
            Self::RetrieveNotification => 0xbf2b,
            Self::CancelSession => 0xbf41,
        }
    }
    fn management(self) -> Option<Management> {
        match self {
            Self::Enable => Some(Management::Enable),
            Self::Disable => Some(Management::Disable),
            Self::Delete => Some(Management::Delete),
            _ => None,
        }
    }
    fn needs_transaction(self) -> bool {
        matches!(
            self,
            Self::Authenticate | Self::PrepareDownload | Self::Install | Self::CancelSession
        )
    }
}
/// Encrypted-scope record. EID is verified from the selected eUICC before the
/// mutation; stable modem identity and operation identity survive profile swaps.
pub struct Record {
    operation: u64,
    revision: u64,
    state: State,
    action: Action,
    reconciling: bool,
    port: Option<EuiccPort>,
    modem: [u8; 32],
    eid: [u8; 16],
    transaction: [u8; 16],
    transaction_len: usize,
    request: Blob,
    result: Option<Blob>,
}
impl Record {
    pub fn state(&self) -> State {
        self.state
    }
    pub fn action(&self) -> Action {
        self.action
    }
    pub fn result(&self) -> Option<&Blob> {
        self.result.as_ref()
    }
    pub fn request(&self) -> &Blob {
        &self.request
    }
    pub fn operation(&self) -> u64 {
        self.operation
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn transaction(&self) -> &[u8] {
        &self.transaction[..self.transaction_len]
    }
    fn commit<S: Store>(&mut self, store: &mut S, state: State) -> Result<(), Error> {
        let revision = self.revision.checked_add(1).ok_or(Error::Exhausted)?;
        let mut bytes = [0; 256];
        let mut pos = 0;
        for value in [
            b"RSP2".as_slice(),
            &self.operation.to_be_bytes(),
            &revision.to_be_bytes(),
            &[
                state as u8,
                self.action as u8 | if self.reconciling { 128 } else { 0 },
                self.transaction_len as u8,
            ],
            &self.modem,
            &self.eid,
            &self.transaction,
            &self.request.id.0.to_be_bytes(),
            &self.request.length.to_be_bytes(),
            &self.request.sha256,
        ] {
            bytes[pos..pos + value.len()].copy_from_slice(value);
            pos += value.len();
        }
        bytes[pos] = u8::from(self.result.is_some());
        pos += 1;
        if let Some(result) = &self.result {
            for value in [
                &result.id.0.to_be_bytes()[..],
                &result.length.to_be_bytes(),
                &result.sha256,
            ] {
                bytes[pos..pos + value.len()].copy_from_slice(value);
                pos += value.len();
            }
        }
        bytes[pos] = u8::from(self.port.is_some());
        bytes[pos + 1] = self.port.map_or(0, |p| p.slot);
        bytes[pos + 2] = self.port.map_or(0, |p| p.port);
        pos += 3;
        let result = store.checkpoint(self.operation, revision, &bytes[..pos]);
        bytes.zeroize();
        result?;
        self.revision = revision;
        self.state = state;
        Ok(())
    }
    pub fn restore(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() != 135 && bytes.len() != 179 {
            return Err(Error::Bounds);
        }
        if &bytes[..4] != b"RSP2" {
            return Err(Error::Invalid);
        }
        let u64_at = |offset: usize| {
            u64::from_be_bytes(bytes[offset..offset + 8].try_into().expect("fixed framing"))
        };
        let u32_at = |offset: usize| {
            u32::from_be_bytes(bytes[offset..offset + 4].try_into().expect("fixed framing"))
        };
        let operation = u64_at(4);
        let revision = u64_at(12);
        let state = match bytes[20] {
            1 => State::Prepared,
            2 => State::Armed,
            3 => State::Completed,
            4 => State::Rejected,
            5 => State::Unknown,
            _ => return Err(Error::Invalid),
        };
        let reconciling = bytes[21] & 128 != 0;
        let action = match bytes[21] & 127 {
            1 => Action::Enable,
            2 => Action::Disable,
            3 => Action::Delete,
            4 => Action::Authenticate,
            5 => Action::PrepareDownload,
            6 => Action::Install,
            7 => Action::Info,
            8 => Action::Challenge,
            9 => Action::NotificationSent,
            10 => Action::ListNotifications,
            11 => Action::RetrieveNotification,
            12 => Action::CancelSession,
            _ => return Err(Error::Invalid),
        };
        let tail = &bytes[bytes.len() - 3..];
        let port = match tail[0] {
            0 if tail[1..] == [0, 0] => None,
            1 => Some(EuiccPort {
                slot: tail[1],
                port: tail[2],
            }),
            _ => return Err(Error::Invalid),
        };
        let transaction_len = bytes[22] as usize;
        let modem = bytes[23..55].try_into().expect("fixed framing");
        let eid: [u8; 16] = bytes[55..71].try_into().expect("fixed framing");
        let transaction = bytes[71..87].try_into().expect("fixed framing");
        let request = Blob {
            id: BlobId(u64_at(87)),
            length: u32_at(95),
            sha256: bytes[99..131].try_into().expect("fixed framing"),
        };
        let result = if bytes[131] == 0 && bytes.len() == 135 {
            None
        } else if bytes[131] == 1 && bytes.len() == 179 {
            Some(Blob {
                id: BlobId(u64_at(132)),
                length: u32_at(140),
                sha256: bytes[144..176].try_into().expect("fixed framing"),
            })
        } else {
            return Err(Error::Invalid);
        };
        if operation == 0
            || revision == 0
            || modem == [0; 32]
            || eid == [0; 16]
            || eid.iter().any(|b| b & 15 > 9 || b >> 4 > 9)
            || transaction_len > 16
            || request.id.0 == 0
            || request.length == 0
            || request.length as usize > es10::MAX_BPP
        {
            return Err(Error::Invalid);
        }
        if action.needs_transaction() && transaction_len == 0
            || state == State::Completed && result.is_none()
            || reconciling && action.management().is_none()
            || action != Action::Install && request.length as usize > es10::MAX_AUTH
            || result
                .as_ref()
                .is_some_and(|b| b.id.0 == 0 || b.length == 0 || b.length as usize > es10::MAX_AUTH)
        {
            return Err(Error::Invalid);
        }
        Ok(Self {
            operation,
            revision,
            state,
            action,
            reconciling,
            port,
            modem,
            eid,
            transaction,
            transaction_len,
            request,
            result,
        })
    }
}
impl Drop for Record {
    fn drop(&mut self) {
        self.modem.zeroize();
        self.eid.zeroize();
        self.transaction.zeroize();
    }
}

fn persist<S: Store>(store: &mut S, bytes: &[u8]) -> Result<Blob, Error> {
    if bytes.is_empty() || bytes.len() > es10::MAX_BPP {
        return Err(Error::Bounds);
    }
    let id = store.reserve(bytes.len() as u32)?;
    let result = (|| {
        for (i, chunk) in bytes.chunks(CHUNK_BYTES).enumerate() {
            store.append(id, (i * CHUNK_BYTES) as u32, chunk)?;
        }
        store.seal(id, bytes.len() as u32, Sha256::digest(bytes).into())
    })();
    if result.is_err() {
        let _ = store.discard(id);
    }
    result
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Phase {
    Idle,
    Select,
    Eid,
    Command,
    Response,
    Done,
}
pub struct Executor<T: ApduTransport> {
    transport: Option<T>,
    record: Record,
    plan: Option<PackagePlan>,
    binding: Binding,
    session: Option<ApduSession>,
    channel: u8,
    phase: Phase,
    awaiting: Option<Ticket>,
    serial: u64,
    deadline: u64,
    last_now: u64,
    segment: usize,
    sent: u32,
    block: u16,
    response: [u8; es10::MAX_AUTH],
    response_len: usize,
    pending: Option<Apdu>,
    observed_iccid: Option<Iccid>,
    remaining: u16,
}
impl<T: ApduTransport> Executor<T> {
    pub fn record(&self) -> &Record {
        &self.record
    }
    pub(crate) fn take_transport(&mut self) -> Result<T, Error> {
        if self.phase != Phase::Done {
            return Err(Error::Busy);
        }
        self.transport.take().ok_or(Error::Stale)
    }
    /// Observe bootstrap data from the selected physical eUICC after EID check.
    #[allow(clippy::too_many_arguments)]
    pub fn query<S: Store>(
        transport: T,
        store: &mut S,
        operation: u64,
        admission: &impl EuiccAuthority,
        eid: [u8; 16],
        channel: u8,
        action: Action,
    ) -> Result<Self, Error> {
        let bytes = match action {
            Action::Info => [0xbf, 0x20, 0],
            Action::Challenge => [0xbf, 0x2e, 0],
            Action::ListNotifications => [0xbf, 0x28, 0],
            _ => return Err(Error::Unsupported),
        };
        Self::prepare(
            transport,
            store,
            operation,
            admission,
            eid,
            channel,
            action,
            &[],
            &bytes,
            None,
        )
    }
    #[allow(clippy::too_many_arguments)]
    pub fn notification_sent<S: Store>(
        transport: T,
        store: &mut S,
        operation: u64,
        admission: &impl EuiccAuthority,
        eid: [u8; 16],
        channel: u8,
        sequence: u32,
    ) -> Result<Self, Error> {
        let mut bytes = [0; 10];
        let n = es10::notification_sent(sequence, &mut bytes)?;
        Self::prepare(
            transport,
            store,
            operation,
            admission,
            eid,
            channel,
            Action::NotificationSent,
            &[],
            &bytes[..n],
            None,
        )
    }
    #[allow(clippy::too_many_arguments)]
    pub fn retrieve_notification<S: Store>(
        transport: T,
        store: &mut S,
        operation: u64,
        admission: &impl EuiccAuthority,
        eid: [u8; 16],
        channel: u8,
        sequence: u32,
    ) -> Result<Self, Error> {
        let mut bytes = [0; 32];
        let n = super::maintenance::retrieve_request(sequence, &mut bytes)?;
        Self::prepare(
            transport,
            store,
            operation,
            admission,
            eid,
            channel,
            Action::RetrieveNotification,
            &[],
            &bytes[..n],
            None,
        )
    }
    #[allow(clippy::too_many_arguments)]
    pub fn cancel_session<S: Store>(
        transport: T,
        store: &mut S,
        operation: u64,
        admission: &impl EuiccAuthority,
        eid: [u8; 16],
        channel: u8,
        transaction: &[u8],
        reason: super::maintenance::CancelReason,
    ) -> Result<Self, Error> {
        let mut bytes = [0; 32];
        let n = super::maintenance::cancel_request(transaction, reason, &mut bytes)?;
        Self::prepare(
            transport,
            store,
            operation,
            admission,
            eid,
            channel,
            Action::CancelSession,
            transaction,
            &bytes[..n],
            None,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn prepare<S: Store>(
        transport: T,
        store: &mut S,
        operation: u64,
        admission: &impl EuiccAuthority,
        eid: [u8; 16],
        channel: u8,
        action: Action,
        transaction: &[u8],
        bytes: &[u8],
        plan: Option<PackagePlan>,
    ) -> Result<Self, Error> {
        if operation == 0
            || channel > 19
            || eid == [0; 16]
            || eid.iter().any(|b| b & 15 > 9 || b >> 4 > 9)
            || transaction.len() > 16
        {
            return Err(Error::Invalid);
        }
        if action.needs_transaction() && transaction.is_empty() {
            return Err(Error::Invalid);
        }
        es10::only(bytes, action.tag())?;
        let request = persist(store, bytes)?;
        Self::prepare_blob(
            transport,
            store,
            operation,
            admission,
            eid,
            channel,
            action,
            transaction,
            request,
            plan,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn prepare_blob<S: Store>(
        transport: T,
        store: &mut S,
        operation: u64,
        admission: &impl EuiccAuthority,
        eid: [u8; 16],
        channel: u8,
        action: Action,
        transaction: &[u8],
        request: Blob,
        plan: Option<PackagePlan>,
    ) -> Result<Self, Error> {
        if operation == 0
            || channel > 19
            || eid == [0; 16]
            || eid.iter().any(|b| b & 15 > 9 || b >> 4 > 9)
            || transaction.len() > 16
            || (action.needs_transaction() && transaction.is_empty())
        {
            return Err(Error::Invalid);
        }
        admission.check_target(&eid, channel)?;
        let mut tx = [0; 16];
        tx[..transaction.len()].copy_from_slice(transaction);
        let mut record = Record {
            operation,
            revision: 0,
            state: State::Prepared,
            action,
            reconciling: false,
            port: admission.apdu_session().map(|s| s.port),
            modem: *admission.modem_identity(),
            eid,
            transaction: tx,
            transaction_len: transaction.len(),
            request,
            result: None,
        };
        record.commit(store, State::Prepared)?;
        Ok(Self {
            transport: Some(transport),
            record,
            plan,
            binding: admission.binding(),
            session: admission.apdu_session(),
            channel,
            phase: Phase::Idle,
            awaiting: None,
            serial: 0,
            deadline: 0,
            last_now: 0,
            segment: 0,
            sent: 0,
            block: 0,
            response: [0; es10::MAX_AUTH],
            response_len: 0,
            pending: None,
            observed_iccid: None,
            remaining: 32768,
        })
    }
    #[allow(clippy::too_many_arguments)]
    pub fn management<S: Store>(
        transport: T,
        store: &mut S,
        operation: u64,
        admission: &impl EuiccAuthority,
        eid: [u8; 16],
        channel: u8,
        action: Management,
        iccid: &Iccid,
    ) -> Result<Self, Error> {
        let mut bytes = [0; 64];
        let n = es10::management(action, iccid, &mut bytes)?;
        let action = match action {
            Management::Enable => Action::Enable,
            Management::Disable => Action::Disable,
            Management::Delete => Action::Delete,
        };
        let result = Self::prepare(
            transport,
            store,
            operation,
            admission,
            eid,
            channel,
            action,
            &[],
            &bytes[..n],
            None,
        );
        bytes.zeroize();
        result
    }
    /// ServerAuthentication.validate must bind the response to the original
    /// challenge and configured host before this function is reached; repeated
    /// here so an arbitrary server response cannot be admitted as a command.
    #[allow(clippy::too_many_arguments)]
    pub fn authenticate<S: Store>(
        transport: T,
        store: &mut S,
        operation: u64,
        admission: &impl EuiccAuthority,
        eid: [u8; 16],
        channel: u8,
        transaction: &[u8],
        challenge: &[u8; 16],
        server: &str,
        matching: &str,
        device_info: &[u8],
        response: &es10::ServerAuthentication<'_>,
        scratch: &mut [u8],
    ) -> Result<Self, Error> {
        response.validate(transaction, challenge, server)?;
        let n = response.encode(matching, device_info, scratch)?;
        let result = Self::prepare(
            transport,
            store,
            operation,
            admission,
            eid,
            channel,
            Action::Authenticate,
            transaction,
            &scratch[..n],
            None,
        );
        scratch.zeroize();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_download<S: Store>(
        transport: T,
        store: &mut S,
        operation: u64,
        admission: &impl EuiccAuthority,
        eid: [u8; 16],
        channel: u8,
        transaction: &[u8],
        offer: &es10::Prepare<'_>,
        confirmation: Option<&str>,
        scratch: &mut [u8],
    ) -> Result<Self, Error> {
        let n = offer.encode(transaction, confirmation, scratch)?;
        let result = Self::prepare(
            transport,
            store,
            operation,
            admission,
            eid,
            channel,
            Action::PrepareDownload,
            transaction,
            &scratch[..n],
            None,
        );
        scratch.zeroize();
        result
    }
    #[allow(clippy::too_many_arguments)]
    pub fn install<S: Store>(
        transport: T,
        store: &mut S,
        operation: u64,
        admission: &impl EuiccAuthority,
        eid: [u8; 16],
        channel: u8,
        transaction: &[u8],
        package: &[u8],
    ) -> Result<Self, Error> {
        let plan = PackagePlan::new(package, transaction)?;
        Self::prepare(
            transport,
            store,
            operation,
            admission,
            eid,
            channel,
            Action::Install,
            transaction,
            package,
            Some(plan),
        )
    }
    /// Admit a sealed package without loading its encrypted profile payload.
    /// Validation reads only DER headers and the <=4 KiB secure-channel block;
    /// execution then reads at most 255 bytes for each STORE DATA command.
    #[allow(clippy::too_many_arguments)]
    pub fn install_blob<S: Store>(
        transport: T,
        store: &mut S,
        operation: u64,
        admission: &impl EuiccAuthority,
        eid: [u8; 16],
        channel: u8,
        transaction: &[u8],
        package: Blob,
    ) -> Result<Self, Error> {
        let plan = PackagePlan::from_blob(store, &package, transaction)?;
        Self::prepare_blob(
            transport,
            store,
            operation,
            admission,
            eid,
            channel,
            Action::Install,
            transaction,
            package,
            Some(plan),
        )
    }
    /// Recovery never blindly repeats STORE DATA. The caller must reconcile
    /// Unknown with read-only GetProfilesInfo/RetrieveNotifications on this EID.
    pub fn recover<S: Store>(store: &mut S, mut record: Record) -> Result<Record, Error> {
        if record.state == State::Armed {
            record.commit(store, State::Unknown)?;
        }
        Ok(record)
    }
    /// Resume an uncertain local management action by observing the target
    /// profile on the same EID. The enable/disable/delete command is never resent.
    pub fn reconcile<S: Store>(
        transport: T,
        store: &mut S,
        mut record: Record,
        admission: &impl EuiccAuthority,
        channel: u8,
    ) -> Result<Self, Error> {
        if !matches!(record.state, State::Unknown | State::Armed)
            || record.action.management().is_none()
            || record.modem != *admission.modem_identity()
            || record.port != admission.apdu_session().map(|s| s.port)
            || channel > 19
        {
            return Err(Error::Forbidden);
        }
        let mut bytes = [0; 64];
        let n = store.read(&record.request, 0, &mut bytes)?;
        if n != record.request.length as usize {
            return Err(Error::Bounds);
        }
        let root = es10::only(
            &bytes[..n],
            if record.reconciling {
                0xbf2d
            } else {
                record.action.tag()
            },
        )?;
        let mut r = TlvReader::new(root, 64, 3)?;
        let selector = r.read()?.ok_or(Error::Invalid)?;
        let value = if selector.tag == 0xa0 {
            es10::only(selector.value, 0x5a)?
        } else if selector.tag == 0x5a {
            selector.value
        } else {
            return Err(Error::Invalid);
        };
        let iccid = Iccid::new(value.try_into().map_err(|_| Error::Invalid)?)?;
        bytes.zeroize();
        let n = es10::profile_query(&iccid, &mut bytes)?;
        record.request = persist(store, &bytes[..n])?;
        bytes.zeroize();
        record.result = None;
        record.reconciling = true;
        record.commit(store, State::Prepared)?;
        Ok(Self {
            transport: Some(transport),
            record,
            plan: None,
            binding: admission.binding(),
            session: admission.apdu_session(),
            channel,
            phase: Phase::Idle,
            awaiting: None,
            serial: 0,
            deadline: 0,
            last_now: 0,
            segment: 0,
            sent: 0,
            block: 0,
            response: [0; es10::MAX_AUTH],
            response_len: 0,
            pending: None,
            observed_iccid: Some(iccid),
            remaining: 32768,
        })
    }
    pub fn begin<S: Store>(
        &mut self,
        store: &mut S,
        admission: &impl EuiccAuthority,
        now: u64,
        deadline: u64,
    ) -> Result<(), Error> {
        self.admit(admission, now)?;
        if self.phase != Phase::Idle || self.record.state != State::Prepared {
            return Err(Error::Busy);
        }
        if deadline <= now {
            return Err(Error::Timeout);
        }
        self.record.commit(store, State::Armed)?;
        self.serial = self
            .record
            .revision
            .checked_mul(65536)
            .ok_or(Error::Exhausted)?;
        self.deadline = deadline;
        self.phase = Phase::Select;
        self.pending = Some(es10::select(self.channel)?);
        Ok(())
    }
    fn admit(&mut self, admission: &impl EuiccAuthority, now: u64) -> Result<(), Error> {
        if let Err(error) = admission.check_target(&self.record.eid, self.channel) {
            self.cancel();
            return Err(error);
        }
        if admission.binding() != self.binding
            || admission.modem_identity() != &self.record.modem
            || admission.apdu_session() != self.session
        {
            self.cancel();
            return Err(Error::Stale);
        }
        if now < self.last_now {
            self.cancel();
            return Err(Error::Invalid);
        }
        self.last_now = now;
        if self.deadline != 0 && now >= self.deadline && self.phase != Phase::Done {
            self.cancel();
            return Err(Error::OutcomeUnknown);
        }
        Ok(())
    }
    /// At most one APDU begin/poll and one <=255-byte blob read per call. The
    /// logical channel stays owned until the terminal correlated result.
    pub fn progress<S: Store>(
        &mut self,
        store: &mut S,
        admission: &impl EuiccAuthority,
        now: u64,
    ) -> Result<State, Error> {
        self.admit(admission, now)?;
        let result = self.progress_inner(store);
        if let Err(error) = result {
            self.cancel();
            let _ = self.record.commit(
                store,
                if error == Error::Rejected {
                    State::Rejected
                } else {
                    State::Unknown
                },
            );
            return Err(error);
        }
        result
    }
    fn progress_inner<S: Store>(&mut self, store: &mut S) -> Result<State, Error> {
        if self.phase == Phase::Idle || self.phase == Phase::Done {
            return Ok(self.record.state);
        }
        if let Some(command) = self.pending.take() {
            self.remaining = self.remaining.checked_sub(1).ok_or(Error::Exhausted)?;
            self.serial = self.serial.checked_add(1).ok_or(Error::Exhausted)?;
            let ticket = Ticket {
                operation: self.record.operation,
                sequence: self.serial,
                binding: self.binding,
                channel: self.channel,
                session: self.session,
            };
            self.awaiting = Some(ticket);
            self.transport
                .as_mut()
                .ok_or(Error::Stale)?
                .begin(ticket, &command, self.deadline)?;
            return Ok(self.record.state);
        }
        let mut bytes = [0; 258];
        let result = self
            .transport
            .as_mut()
            .ok_or(Error::Stale)?
            .poll(&mut bytes);
        let outcome = (|| {
            let Some(reply) = result? else {
                return Ok(self.record.state);
            };
            if self.awaiting != Some(reply.ticket) {
                return Ok(self.record.state);
            }
            if reply.length > bytes.len() {
                return Err(Error::Bounds);
            }
            self.awaiting = None;
            let response = uicc::response(&bytes[..reply.length])?;
            if !matches!(
                response.status,
                uicc::Status::Success | uicc::Status::MoreData(_)
            ) {
                return Err(Error::Rejected);
            }
            if self.response_len + response.data.len() > self.response.len() {
                return Err(Error::Bounds);
            }
            self.response[self.response_len..self.response_len + response.data.len()]
                .copy_from_slice(response.data);
            self.response_len += response.data.len();
            if let uicc::Status::MoreData(length) = response.status {
                self.pending = Some(es10::get_response(self.channel, length)?);
                return Ok(self.record.state);
            }
            match self.phase {
                Phase::Select => {
                    self.clear_response();
                    self.phase = Phase::Eid;
                    self.pending = Some(es10::store_data(
                        self.channel,
                        0,
                        true,
                        &[0xbf, 0x3e, 3, 0x5c, 1, 0x5a],
                    )?);
                }
                Phase::Eid => {
                    if es10::eid(&self.response[..self.response_len])? != self.record.eid {
                        return Err(Error::Stale);
                    }
                    self.clear_response();
                    self.phase = Phase::Command;
                    self.next_block(store)?;
                }
                Phase::Command => {
                    if self.response_len != 0 {
                        // Any early nonempty result terminates transfer. It may
                        // report a rejection; it must never mark a partial BPP installed.
                        return Err(Error::Rejected);
                    }
                    self.next_block(store)?;
                }
                Phase::Response => {
                    let response = &self.response[..self.response_len];
                    let mut completed = true;
                    if self.record.reconciling {
                        let state = es10::observed_profile(
                            response,
                            self.observed_iccid.as_ref().ok_or(Error::Invalid)?,
                        )?;
                        completed = match self.record.action {
                            Action::Enable => state == Some(true),
                            Action::Disable => state == Some(false),
                            Action::Delete => state.is_none(),
                            _ => return Err(Error::Invalid),
                        };
                    } else if let Some(action) = self.record.action.management() {
                        es10::management_result(action, response)?;
                    } else if self.record.action == Action::Info {
                        super::es9::validate_info(response)?;
                    } else if self.record.action == Action::Challenge {
                        es10::challenge(response)?;
                    } else if self.record.action == Action::NotificationSent {
                        let status = es10::only(es10::only(response, 0xbf30)?, 0x80)?;
                        if status != [0] && status != [1] {
                            return Err(Error::Rejected);
                        }
                    } else if self.record.action == Action::ListNotifications {
                        super::maintenance::list(response)?;
                    } else if matches!(
                        self.record.action,
                        Action::RetrieveNotification | Action::CancelSession
                    ) {
                        let mut request = Zeroizing::new([0; 64]);
                        let n = store.read(&self.record.request, 0, &mut request[..])?;
                        if n != self.record.request.length as usize {
                            return Err(Error::Bounds);
                        }
                        if self.record.action == Action::RetrieveNotification {
                            let sequence = super::maintenance::request_sequence(&request[..n])?;
                            super::maintenance::retrieved(response, sequence)?;
                        } else {
                            let reason = super::maintenance::request_reason(&request[..n])?;
                            super::maintenance::cancel_response(
                                response,
                                self.record.transaction(),
                                Some(reason),
                            )?;
                        }
                    } else if self.record.action == Action::Install {
                        installation_result(response, self.record.transaction())?;
                    } else {
                        es10::authenticated_response(
                            self.record.action.tag(),
                            response,
                            self.record.transaction(),
                        )?;
                        let mut request = Zeroizing::new([0; es10::MAX_AUTH]);
                        let length = self.record.request.length as usize;
                        if length > request.len() {
                            return Err(Error::Bounds);
                        }
                        for (i, part) in request[..length].chunks_mut(CHUNK_BYTES).enumerate() {
                            if store.read(&self.record.request, (i * CHUNK_BYTES) as u32, part)?
                                != part.len()
                            {
                                return Err(Error::Bounds);
                            }
                        }
                        es10::correlate_authentication(
                            self.record.action.tag(),
                            &request[..length],
                            response,
                        )?;
                    }
                    self.record.result = Some(persist(store, response)?);
                    self.record.commit(
                        store,
                        if completed {
                            State::Completed
                        } else {
                            State::Rejected
                        },
                    )?;
                    self.clear_response();
                    self.phase = Phase::Done;
                }
                _ => return Err(Error::Invalid),
            }
            Ok(self.record.state)
        })();
        bytes.zeroize();
        outcome
    }
    fn next_block<S: Store>(&mut self, store: &mut S) -> Result<(), Error> {
        let range = if let Some(plan) = &self.plan {
            *plan.segments().get(self.segment).ok_or(Error::Invalid)?
        } else {
            Segment {
                offset: 0,
                length: self.record.request.length,
            }
        };
        if self.sent == range.length {
            self.segment += 1;
            self.sent = 0;
            self.block = 0;
            if self
                .plan
                .as_ref()
                .is_none_or(|p| self.segment >= p.segments().len())
            {
                return Err(Error::Invalid);
            }
            return self.next_block(store);
        }
        let n = (range.length - self.sent).min(255) as usize;
        let mut bytes = [0; 255];
        let result = (|| {
            if store.read(
                &self.record.request,
                range.offset + self.sent,
                &mut bytes[..n],
            )? != n
            {
                return Err(Error::Bounds);
            }
            let last = self.sent + n as u32 == range.length;
            let block = u8::try_from(self.block).map_err(|_| Error::Bounds)?;
            self.pending = Some(es10::store_data(self.channel, block, last, &bytes[..n])?);
            self.sent += n as u32;
            self.block += 1;
            let final_segment = self
                .plan
                .as_ref()
                .is_none_or(|p| self.segment + 1 == p.segments().len());
            self.phase = if last && final_segment {
                Phase::Response
            } else {
                Phase::Command
            };
            Ok(())
        })();
        bytes.zeroize();
        result
    }
    fn clear_response(&mut self) {
        self.response.zeroize();
        self.response_len = 0;
    }
    pub fn cancel(&mut self) {
        if let Some(ticket) = self.awaiting.take()
            && let Some(transport) = self.transport.as_mut()
        {
            transport.cancel(ticket);
        }
        self.pending = None;
        self.clear_response();
        self.phase = Phase::Done;
    }
    pub fn revoke<S: Store>(&mut self, store: &mut S) -> Result<(), Error> {
        self.cancel();
        if self.record.state == State::Armed {
            self.record.commit(store, State::Unknown)?;
        }
        Ok(())
    }
}
impl<T: ApduTransport> Drop for Executor<T> {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// A successful eUICC-signed installation receipt, with exact transaction ID.
/// Actual profile activation/radio readiness must be observed separately.
pub fn installation_result(bytes: &[u8], transaction: &[u8]) -> Result<(), Error> {
    let mut root = TlvReader::new(es10::only(bytes, 0xbf37)?, es10::MAX_AUTH, 3)?;
    let data = root.read()?.ok_or(Error::Invalid)?;
    let sig = root.read()?.ok_or(Error::Invalid)?;
    if data.tag != 0xbf27 || sig.tag != 0x5f37 || sig.value.len() != 64 || root.read()?.is_some() {
        return Err(Error::Invalid);
    }
    let mut fields = TlvReader::new(data.value, es10::MAX_AUTH, 5)?;
    let tx = fields.read()?.ok_or(Error::Invalid)?;
    if tx.tag != 0x80 || tx.value != transaction {
        return Err(Error::Stale);
    }
    let metadata = fields.read()?.ok_or(Error::Invalid)?;
    if metadata.tag != 0xbf2f || metadata.value.is_empty() {
        return Err(Error::Invalid);
    }
    es10::notification_metadata(metadata.value)?;
    let mut result = fields.read()?.ok_or(Error::Invalid)?;
    if result.tag == 6 {
        result = fields.read()?.ok_or(Error::Invalid)?;
    }
    if result.tag != 0xa2 || fields.read()?.is_some() {
        return Err(Error::Invalid);
    }
    let mut choice = TlvReader::new(result.value, es10::MAX_AUTH, 2)?;
    let outcome = choice.read()?.ok_or(Error::Invalid)?;
    if choice.read()?.is_some() {
        return Err(Error::Invalid);
    }
    if outcome.tag == 0xa1 {
        return Err(Error::Rejected);
    }
    if outcome.tag != 0xa0 {
        return Err(Error::Invalid);
    }
    let mut success = TlvReader::new(outcome.value, es10::MAX_AUTH, 3)?;
    let aid = success.read()?.ok_or(Error::Invalid)?;
    let response = success.read()?.ok_or(Error::Invalid)?;
    if aid.tag != 0x4f
        || !(5..=16).contains(&aid.value.len())
        || response.tag != 4
        || success.read()?.is_some()
    {
        return Err(Error::Invalid);
    }
    Ok(())
}
