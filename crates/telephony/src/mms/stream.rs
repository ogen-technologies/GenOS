//! Durable streaming MM1 workflows. Buffers and authentication live at the
//! storage/HTTP boundary; no caller-supplied "already durable" boolean exists.
use super::*;
use crate::{
    carrier::Admission,
    private_io::{Blob, BlobId, CHUNK_BYTES, Store},
};
use sha2::{Digest, Sha256};

/// Owned safe correlation metadata from a fully validated immutable blob.
pub struct Summary {
    pub kind: Kind,
    pub version: u8,
    pub transaction: Text<64>,
    pub message_id: Text<256>,
    pub status: Option<u8>,
    pub from: Text<64>,
    pub to: [Option<Text<64>>; MAX_RECIPIENTS],
    pub subject: Text<256>,
    pub date: Option<u64>,
    pub parts: [Option<PartSummary>; MAX_PARTS],
}
/// An authenticated range in the same immutable blob, never a file path or URL.
/// MIME and names are descriptive; consumers must separately admit decoders.
pub struct PartSummary {
    pub media_type: Text<128>,
    pub name: Text<128>,
    pub charset: Option<u16>,
    pub offset: u32,
    pub length: u32,
}
const _: () = assert!(core::mem::size_of::<Summary>() <= 4096);

/// Validate one whole immutable PDU without loading its attachments into RAM.
/// At most ten bounded reads (one header, one count, eight part headers),
/// <=4 KiB scratch. The sealed manifest authenticates skipped attachment bytes.
pub fn validate_blob<S: Store>(store: &mut S, blob: &Blob) -> Result<Summary, Error> {
    if blob.length == 0 || blob.length as usize > MAX_PDU {
        return Err(Error::Bounds);
    }
    let mut scratch = [0; CHUNK_BYTES];
    let result = (|| {
        let count = read(store, blob, 0, &mut scratch)?;
        let (message, body) = decode_internal(&scratch[..count], true)?;
        let mut summary = Summary {
            kind: message.kind,
            version: message.version,
            transaction: Text::new(message.transaction_id.unwrap_or(""))?,
            message_id: Text::new(message.message_id.unwrap_or(""))?,
            status: message.status,
            from: Text::new(message.from.unwrap_or(""))?,
            to: core::array::from_fn(|_| None),
            subject: Text::new(message.subject.unwrap_or(""))?,
            date: message.date,
            parts: core::array::from_fn(|_| None),
        };
        for (out, value) in summary.to.iter_mut().zip(message.to) {
            *out = value.map(Text::new).transpose()?;
        }
        let Some(offset) = body else {
            if count != blob.length as usize {
                return Err(Error::Bounds);
            }
            return Ok(summary);
        };
        let count = read(store, blob, offset as u32, &mut scratch[..5])?;
        let mut r = Reader::new(&scratch[..count]);
        let parts = r.uintvar()?;
        if parts == 0 || parts > MAX_PARTS {
            return Err(Error::Bounds);
        }
        let mut offset = offset + r.pos;
        for part in 0..parts {
            let count = read(store, blob, offset as u32, &mut scratch[..1034])?;
            let mut r = Reader::new(&scratch[..count]);
            let header_len = r.uintvar()?;
            let data_len = r.uintvar()?;
            if header_len > 1024 {
                return Err(Error::Bounds);
            }
            let mut h = Reader::new(r.take(header_len)?);
            let (media, charset, name) = content_type(&mut h)?;
            media_type(media)?;
            if let Some(name) = name {
                string(name, 128)?;
            }
            let (mut location, mut id) = (false, false);
            while !h.done() {
                match h.byte()? {
                    0x8e if !location => {
                        token(h.text(256)?, 256)?;
                        location = true;
                    }
                    0xc0 if !id => {
                        if h.byte()? != b'"' {
                            return Err(Error::Invalid);
                        }
                        token(h.text(128)?, 128)?;
                        id = true;
                    }
                    _ => return Err(Error::Unsupported),
                }
            }
            let data_offset = offset.checked_add(r.pos).ok_or(Error::Bounds)?;
            summary.parts[part] = Some(PartSummary {
                media_type: Text::new(media)?,
                name: Text::new(name.unwrap_or(""))?,
                charset,
                offset: u32::try_from(data_offset).map_err(|_| Error::Bounds)?,
                length: u32::try_from(data_len).map_err(|_| Error::Bounds)?,
            });
            offset = offset
                .checked_add(r.pos)
                .and_then(|v| v.checked_add(data_len))
                .ok_or(Error::Bounds)?;
            if offset > blob.length as usize {
                return Err(Error::Bounds);
            }
        }
        if offset != blob.length as usize {
            return Err(Error::Invalid);
        }
        Ok(summary)
    })();
    scratch.zeroize();
    result
}
fn read<S: Store>(
    store: &mut S,
    blob: &Blob,
    offset: u32,
    output: &mut [u8],
) -> Result<usize, Error> {
    let remaining = blob.length.checked_sub(offset).ok_or(Error::Bounds)? as usize;
    let expected = remaining.min(output.len());
    let count = store.read(blob, offset, output)?;
    if count != expected {
        return Err(Error::Invalid);
    }
    Ok(count)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StreamTicket {
    pub operation: u64,
    pub sequence: u64,
    pub binding: Binding,
    pub profile_revision: u64,
}
pub struct Request<'a> {
    pub method: Method,
    pub url: &'a HttpUrl,
    pub profile: &'a Profile,
    pub length: u32,
    pub maximum: u32,
    pub deadline: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    Head {
        ticket: StreamTicket,
        status: u16,
        mms: bool,
        length: u32,
    },
    Data {
        ticket: StreamTicket,
        length: usize,
    },
    End {
        ticket: StreamTicket,
    },
}
pub trait Transport {
    /// Open one admitted route, no redirects and no automatic POST retries.
    fn begin(&mut self, ticket: StreamTicket, request: Request<'_>) -> Result<(), Error>;
    fn write(&mut self, ticket: StreamTicket, offset: u32, bytes: &[u8]) -> Result<usize, Error>;
    /// Exactly one bounded head/data/end event. Data is copied into output.
    fn poll(&mut self, output: &mut [u8]) -> Result<Option<Event>, Error>;
    fn cancel(&mut self, ticket: StreamTicket);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum State {
    Prepared = 1,
    Armed = 2,
    Received = 3,
    Submitted = 4,
    Acknowledging = 5,
    Complete = 6,
    Unknown = 7,
    Rejected = 8,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    Send,
    Retrieve(RetrievalMode),
}
/// The checkpoint is private, scoped and authenticated by Store. Every network
/// effect is preceded by its durable transition; recovery never retries Send.
pub struct Record {
    operation: u64,
    revision: u64,
    state: State,
    mode: Mode,
    stable_sim: [u8; 32],
    modem: [u8; 32],
    profile_revision: u64,
    transaction: Text<64>,
    version: u8,
    url: HttpUrl,
    blob: Option<Blob>,
    expiry: u64,
}
impl Record {
    pub fn state(&self) -> State {
        self.state
    }
    pub fn blob(&self) -> Option<&Blob> {
        self.blob.as_ref()
    }
    pub fn operation(&self) -> u64 {
        self.operation
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn stable_sim(&self) -> &[u8; 32] {
        &self.stable_sim
    }
    pub fn modem_identity(&self) -> &[u8; 32] {
        &self.modem
    }
    pub fn transaction(&self) -> &str {
        self.transaction.as_str()
    }
    pub fn outgoing(&self) -> bool {
        self.mode == Mode::Send
    }
    pub fn url(&self) -> &HttpUrl {
        &self.url
    }
    fn commit<S: Store>(&mut self, store: &mut S, state: State) -> Result<(), Error> {
        let revision = self.revision.checked_add(1).ok_or(Error::Exhausted)?;
        let mut output = [0; 1024];
        let mut w = Writer {
            data: &mut output,
            pos: 0,
        };
        w.bytes(b"MMD1")?;
        w.bytes(&self.operation.to_be_bytes())?;
        w.bytes(&revision.to_be_bytes())?;
        w.bytes(&[
            state as u8,
            match self.mode {
                Mode::Send => 0,
                Mode::Retrieve(RetrievalMode::Immediate) => 1,
                Mode::Retrieve(RetrievalMode::Deferred) => 2,
            },
            self.version,
        ])?;
        w.bytes(&self.stable_sim)?;
        w.bytes(&self.modem)?;
        w.bytes(&self.profile_revision.to_be_bytes())?;
        w.bytes(&self.expiry.to_be_bytes())?;
        w.text(self.transaction.as_str())?;
        w.text(self.url.as_str())?;
        if let Some(blob) = &self.blob {
            w.byte(1)?;
            w.bytes(&blob.id.0.to_be_bytes())?;
            w.bytes(&blob.length.to_be_bytes())?;
            w.bytes(&blob.sha256)?;
        } else {
            w.byte(0)?;
        }
        let len = w.pos;
        let result = store.checkpoint(self.operation, revision, &output[..len]);
        output.zeroize();
        result?;
        self.revision = revision;
        self.state = state;
        Ok(())
    }
    pub fn restore(data: &[u8]) -> Result<Self, Error> {
        if data.len() > 1024 {
            return Err(Error::Bounds);
        }
        let mut r = Reader::new(data);
        if r.take(4)? != b"MMD1" {
            return Err(Error::Invalid);
        }
        let operation = u64::from_be_bytes(r.take(8)?.try_into().map_err(|_| Error::Bounds)?);
        let revision = u64::from_be_bytes(r.take(8)?.try_into().map_err(|_| Error::Bounds)?);
        let state = match r.byte()? {
            1 => State::Prepared,
            2 => State::Armed,
            3 => State::Received,
            4 => State::Submitted,
            5 => State::Acknowledging,
            6 => State::Complete,
            7 => State::Unknown,
            8 => State::Rejected,
            _ => return Err(Error::Invalid),
        };
        let mode = match r.byte()? {
            0 => Mode::Send,
            1 => Mode::Retrieve(RetrievalMode::Immediate),
            2 => Mode::Retrieve(RetrievalMode::Deferred),
            _ => return Err(Error::Invalid),
        };
        let version = r.byte()?;
        let stable_sim = r.take(32)?.try_into().map_err(|_| Error::Bounds)?;
        let modem = r.take(32)?.try_into().map_err(|_| Error::Bounds)?;
        let profile_revision =
            u64::from_be_bytes(r.take(8)?.try_into().map_err(|_| Error::Bounds)?);
        let expiry = u64::from_be_bytes(r.take(8)?.try_into().map_err(|_| Error::Bounds)?);
        let transaction = Text::new(r.text(64)?)?;
        let url = HttpUrl::new(r.text(512)?)?;
        let blob = match r.byte()? {
            0 => None,
            1 => Some(Blob {
                id: BlobId(u64::from_be_bytes(
                    r.take(8)?.try_into().map_err(|_| Error::Bounds)?,
                )),
                length: u32::from_be_bytes(r.take(4)?.try_into().map_err(|_| Error::Bounds)?),
                sha256: r.take(32)?.try_into().map_err(|_| Error::Bounds)?,
            }),
            _ => return Err(Error::Invalid),
        };
        r.finish()?;
        if operation == 0
            || revision == 0
            || profile_revision == 0
            || stable_sim == [0; 32]
            || modem == [0; 32]
            || !(0x10..=0x13).contains(&version)
            || blob
                .as_ref()
                .is_some_and(|b| b.id.0 == 0 || b.length == 0 || b.length as usize > MAX_PDU)
        {
            return Err(Error::Invalid);
        }
        if matches!(mode, Mode::Send) && blob.is_none()
            || state == State::Received && blob.is_none()
        {
            return Err(Error::Invalid);
        }
        Ok(Self {
            operation,
            revision,
            state,
            mode,
            stable_sim,
            modem,
            profile_revision,
            transaction,
            version,
            url,
            blob,
            expiry,
        })
    }
    fn admits(&self, admission: &Admission, profile: &Profile) -> Result<(), Error> {
        profile.select(admission.binding(), Role::Mms)?;
        if &self.stable_sim != admission.stable_sim()
            || &self.modem != admission.modem_identity()
            || self.profile_revision != profile.revision()
        {
            return Err(Error::Stale);
        }
        Ok(())
    }
}
impl Drop for Record {
    fn drop(&mut self) {
        self.stable_sim.zeroize();
        self.modem.zeroize();
    }
}

struct Transfer {
    ticket: StreamTicket,
    deadline: u64,
    sent: u32,
    received: u32,
    expected: Option<u32>,
    staging: Option<BlobId>,
    hash: Sha256,
    control: [u8; 128],
    control_len: usize,
}
impl Drop for Transfer {
    fn drop(&mut self) {
        self.control.zeroize();
    }
}
pub struct Service<T: Transport> {
    transport: T,
    record: Record,
    active: Option<Transfer>,
    last_now: u64,
}
impl<T: Transport> Service<T> {
    pub fn record(&self) -> &Record {
        &self.record
    }
    /// Validates a sealed immutable upload and commits intent before begin().
    pub fn outgoing<S: Store>(
        transport: T,
        store: &mut S,
        operation: u64,
        admission: &Admission,
        profile: &Profile,
        blob: Blob,
    ) -> Result<Self, Error> {
        profile.select(admission.binding(), Role::Mms)?;
        if operation == 0
            || blob.length as usize > profile.mms().ok_or(Error::Unsupported)?.max_bytes()
        {
            return Err(Error::Bounds);
        }
        let summary = validate_blob(store, &blob)?;
        if summary.kind != Kind::SendRequest {
            return Err(Error::Invalid);
        }
        let mut record = Record {
            operation,
            revision: 0,
            state: State::Prepared,
            mode: Mode::Send,
            stable_sim: *admission.stable_sim(),
            modem: *admission.modem_identity(),
            profile_revision: profile.revision(),
            transaction: summary.transaction,
            version: summary.version,
            url: profile.mms().ok_or(Error::Unsupported)?.mmsc().clone(),
            blob: Some(blob),
            expiry: u64::MAX,
        };
        record.commit(store, State::Prepared)?;
        Ok(Self {
            transport,
            record,
            active: None,
            last_now: 0,
        })
    }
    #[allow(clippy::too_many_arguments)]
    pub fn incoming<S: Store>(
        transport: T,
        store: &mut S,
        operation: u64,
        admission: &Admission,
        profile: &Profile,
        notification: &Message<'_>,
        mode: RetrievalMode,
        received_at: u64,
    ) -> Result<Self, Error> {
        profile.select(admission.binding(), Role::Mms)?;
        notification.validate()?;
        if operation == 0 || notification.kind != Kind::Notification {
            return Err(Error::Invalid);
        }
        let settings = profile.mms().ok_or(Error::Unsupported)?;
        if notification.message_size.ok_or(Error::Invalid)? > settings.max_bytes() as u64 {
            return Err(Error::Bounds);
        }
        let url = HttpUrl::new(notification.content_location.ok_or(Error::Invalid)?)?;
        if !settings.permits(&url) {
            return Err(Error::Forbidden);
        }
        let expiry = received_at
            .checked_add(
                notification
                    .expiry_seconds
                    .ok_or(Error::Invalid)?
                    .checked_mul(1_000_000)
                    .ok_or(Error::Bounds)?,
            )
            .ok_or(Error::Bounds)?;
        let mut record = Record {
            operation,
            revision: 0,
            state: State::Prepared,
            mode: Mode::Retrieve(mode),
            stable_sim: *admission.stable_sim(),
            modem: *admission.modem_identity(),
            profile_revision: profile.revision(),
            transaction: Text::new(notification.transaction_id.ok_or(Error::Invalid)?)?,
            version: notification.version,
            url,
            blob: None,
            expiry,
        };
        record.commit(store, State::Prepared)?;
        Ok(Self {
            transport,
            record,
            active: None,
            last_now: 0,
        })
    }
    /// Recovery performs no network I/O. Any armed upload/ack is uncertain;
    /// a sealed Received record can be acknowledged after current admission.
    pub fn recover<S: Store>(
        transport: T,
        store: &mut S,
        mut record: Record,
    ) -> Result<Self, Error> {
        if matches!(record.state, State::Armed | State::Acknowledging)
            || (record.state == State::Prepared && matches!(record.mode, Mode::Retrieve(_)))
        {
            record.commit(store, State::Unknown)?;
        }
        Ok(Self {
            transport,
            record,
            active: None,
            last_now: 0,
        })
    }
    fn time(&mut self, now: u64) -> Result<(), Error> {
        if now < self.last_now {
            self.cancel();
            return Err(Error::Invalid);
        }
        self.last_now = now;
        if self.active.as_ref().is_some_and(|a| now >= a.deadline) {
            self.cancel();
            return Err(Error::OutcomeUnknown);
        }
        Ok(())
    }
    /// Incoming deadlines are capped to the original notification expiry. After
    /// reboot, a fresh notification is required to start an uncompleted GET;
    /// an obsolete monotonic timestamp cannot extend server retention.
    pub fn begin<S: Store>(
        &mut self,
        store: &mut S,
        admission: &Admission,
        profile: &Profile,
        now: u64,
        deadline: u64,
    ) -> Result<(), Error> {
        self.time(now)?;
        self.record.admits(admission, profile)?;
        if self.active.is_some() || self.record.state != State::Prepared {
            return Err(Error::Busy);
        }
        let deadline = deadline.min(self.record.expiry);
        if deadline <= now {
            return Err(Error::Timeout);
        }
        let settings = profile.mms().ok_or(Error::Unsupported)?;
        let length = if self.record.mode == Mode::Send {
            self.record.blob.as_ref().ok_or(Error::Invalid)?.length
        } else {
            0
        };
        self.record.commit(store, State::Armed)?;
        let ticket = StreamTicket {
            operation: self.record.operation,
            sequence: self.record.revision,
            binding: admission.binding(),
            profile_revision: profile.revision(),
        };
        self.active = Some(Transfer {
            ticket,
            deadline,
            sent: 0,
            received: 0,
            expected: None,
            staging: None,
            hash: Sha256::new(),
            control: [0; 128],
            control_len: 0,
        });
        if let Err(error) = self.transport.begin(
            ticket,
            Request {
                method: if self.record.mode == Mode::Send {
                    Method::Post
                } else {
                    Method::Get
                },
                url: &self.record.url,
                profile,
                length,
                maximum: settings.max_bytes() as u32,
                deadline,
            },
        ) {
            self.cancel();
            return Err(error);
        }
        Ok(())
    }
    /// One bounded blob read/write or one HTTP event per call. An End event is
    /// followed by seal, validation and durable record publication before Received.
    pub fn progress<S: Store>(
        &mut self,
        store: &mut S,
        admission: &Admission,
        profile: &Profile,
        now: u64,
    ) -> Result<State, Error> {
        self.time(now)?;
        if let Err(error) = self.record.admits(admission, profile) {
            self.cancel();
            return Err(error);
        }
        let Some(active) = self.active.as_ref() else {
            return Ok(self.record.state);
        };
        if active.ticket.binding != admission.binding() {
            self.cancel();
            return Err(Error::Stale);
        }
        let mut scratch = [0; CHUNK_BYTES];
        let result = self.progress_inner(store, profile, &mut scratch);
        scratch.zeroize();
        if let Err(error) = result {
            let _ = self.abort(store);
            return Err(if self.record.mode == Mode::Send {
                Error::OutcomeUnknown
            } else {
                error
            });
        }
        result
    }
    fn progress_inner<S: Store>(
        &mut self,
        store: &mut S,
        profile: &Profile,
        scratch: &mut [u8; CHUNK_BYTES],
    ) -> Result<State, Error> {
        let active = self.active.as_mut().ok_or(Error::Stale)?;
        let sending = if self.record.state == State::Acknowledging {
            active.control_len as u32
        } else if self.record.mode == Mode::Send {
            self.record.blob.as_ref().ok_or(Error::Invalid)?.length
        } else {
            0
        };
        if active.sent < sending {
            let count = if self.record.state == State::Acknowledging {
                let n = (sending - active.sent) as usize;
                scratch[..n]
                    .copy_from_slice(&active.control[active.sent as usize..sending as usize]);
                n
            } else {
                read(
                    store,
                    self.record.blob.as_ref().ok_or(Error::Invalid)?,
                    active.sent,
                    scratch,
                )?
            };
            let written = self
                .transport
                .write(active.ticket, active.sent, &scratch[..count])?;
            if written > count {
                return Err(Error::Invalid);
            }
            active.sent += written as u32;
            return Ok(self.record.state);
        }
        let Some(event) = self.transport.poll(scratch)? else {
            return Ok(self.record.state);
        };
        let ticket = match event {
            Event::Head { ticket, .. } | Event::Data { ticket, .. } | Event::End { ticket } => {
                ticket
            }
        };
        if ticket != active.ticket {
            return Ok(self.record.state);
        }
        match event {
            Event::Head {
                status,
                mms,
                length,
                ..
            } => {
                if active.expected.is_some() || !(200..300).contains(&status) {
                    return Err(Error::Rejected);
                }
                if self.record.state == State::Acknowledging {
                    if length != 0 {
                        return Err(Error::Invalid);
                    }
                } else {
                    if !mms
                        || length == 0
                        || length as usize > profile.mms().ok_or(Error::Unsupported)?.max_bytes()
                    {
                        return Err(Error::Bounds);
                    }
                    active.staging = Some(store.reserve(length)?);
                }
                active.expected = Some(length);
            }
            Event::Data { length, .. } => {
                let expected = active.expected.ok_or(Error::Invalid)?;
                if length == 0
                    || length > scratch.len()
                    || length as u32 > expected - active.received
                {
                    return Err(Error::Bounds);
                }
                store.append(
                    active.staging.ok_or(Error::Invalid)?,
                    active.received,
                    &scratch[..length],
                )?;
                active.hash.update(&scratch[..length]);
                active.received += length as u32;
            }
            Event::End { .. } => {
                if active.expected != Some(active.received) {
                    return Err(Error::Bounds);
                }
                if self.record.state == State::Acknowledging {
                    self.record.commit(store, State::Complete)?;
                    self.active = None;
                    return Ok(State::Complete);
                }
                let id = active.staging.ok_or(Error::Invalid)?;
                let hash: [u8; 32] = active.hash.clone().finalize().into();
                let blob = store.seal(id, active.received, hash)?;
                let summary = validate_blob(store, &blob)?;
                if self.record.mode == Mode::Send {
                    if summary.kind != Kind::SendConfirmation
                        || summary.transaction != self.record.transaction
                    {
                        return Err(Error::Stale);
                    }
                    let state = if summary.status == Some(0x80) {
                        State::Submitted
                    } else {
                        State::Rejected
                    };
                    // Keep the immutable server response for durable reconciliation.
                    self.record.blob = Some(blob);
                    self.record.commit(store, state)?;
                    self.active = None;
                    return Ok(state);
                }
                if summary.kind != Kind::RetrieveConfirmation
                    || summary.status.unwrap_or(0x80) != 0x80
                {
                    return Err(Error::Rejected);
                }
                if self.record.mode == Mode::Retrieve(RetrievalMode::Immediate) {
                    if !summary.transaction.is_empty()
                        && summary.transaction != self.record.transaction
                    {
                        return Err(Error::Stale);
                    }
                } else {
                    self.record.transaction = summary.transaction;
                }
                self.record.version = summary.version;
                self.record.blob = Some(blob);
                self.record.commit(store, State::Received)?;
                self.active = None;
                return Ok(State::Received);
            }
        }
        Ok(self.record.state)
    }
    /// Store already committed the Received record and sealed PDU in progress.
    /// This explicit call applies the current delivery-report consent.
    pub fn acknowledge<S: Store>(
        &mut self,
        store: &mut S,
        admission: &Admission,
        profile: &Profile,
        report_allowed: bool,
        now: u64,
        deadline: u64,
    ) -> Result<(), Error> {
        self.time(now)?;
        self.record.admits(admission, profile)?;
        if self.record.state != State::Received || self.active.is_some() {
            return Err(Error::Invalid);
        }
        if deadline <= now {
            return Err(Error::Timeout);
        }
        if self.record.transaction.is_empty() {
            self.record.commit(store, State::Complete)?;
            return Ok(());
        }
        let mut control = [0; 128];
        let mut message = Message::new(
            if self.record.mode == Mode::Retrieve(RetrievalMode::Immediate) {
                Kind::NotifyResponse
            } else {
                Kind::Acknowledge
            },
        );
        message.version = self.record.version;
        message.transaction_id = Some(self.record.transaction.as_str());
        message.report_allowed = Some(report_allowed);
        if message.kind == Kind::NotifyResponse {
            message.status = Some(0x81);
        }
        let len = encode(&message, &mut control)?;
        self.record.commit(store, State::Acknowledging)?;
        let ticket = StreamTicket {
            operation: self.record.operation,
            sequence: self.record.revision,
            binding: admission.binding(),
            profile_revision: profile.revision(),
        };
        self.active = Some(Transfer {
            ticket,
            deadline,
            sent: 0,
            received: 0,
            expected: None,
            staging: None,
            hash: Sha256::new(),
            control,
            control_len: len,
        });
        let result = self.transport.begin(
            ticket,
            Request {
                method: Method::Post,
                url: profile.mms().ok_or(Error::Unsupported)?.mmsc(),
                profile,
                length: len as u32,
                maximum: 0,
                deadline,
            },
        );
        if result.is_err() {
            self.cancel();
        }
        result
    }
    pub fn cancel(&mut self) {
        if let Some(active) = self.active.take() {
            self.transport.cancel(active.ticket);
        }
    }
    /// Revoke the network request, reclaim staging and persist uncertainty.
    /// Call before dropping the service on lock/session revocation.
    pub fn abort<S: Store>(&mut self, store: &mut S) -> Result<(), Error> {
        let staging = self.active.as_ref().and_then(|a| a.staging);
        self.cancel();
        if let Some(id) = staging {
            store.discard(id)?;
        }
        if matches!(self.record.state, State::Armed | State::Acknowledging) {
            self.record.commit(store, State::Unknown)?;
        }
        Ok(())
    }
}
impl<T: Transport> Drop for Service<T> {
    fn drop(&mut self) {
        self.cancel();
    }
}
