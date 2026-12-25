//! Bounded background connectors. `new` admits a job, `poll` resolves a real
//! protocol receipt, and cancellation never manufactures a retryable mutation.
mod buffer;
mod http;
mod mqtt;
pub mod network;
mod value;
mod websocket;
use alloc::{boxed::Box, format, string::String, vec::Vec};
use base64ct::{Base64, Encoding};
use buffer::Queue;
use core::{fmt::Write as _, task::Poll};
use gen_project_runtime::protocol::{Frames, modbus::ModbusClient};
use gen_studio::{Authentication, Connection, Framing, Request, RequestKind, Transport, Value};
use zeroize::{Zeroize, Zeroizing};
pub const MESSAGE_BYTES: usize = 16 * 1024;
pub const POLL_BYTES: usize = 4096;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    Capacity,
    Denied,
    Closed,
    Timeout,
    Transport,
    Protocol,
    Indeterminate,
    Unavailable,
}
pub type Result<T> = core::result::Result<T, Error>;
/// The implementation owns an already admitted stream. Writes return Ready only
/// after bytes reach the transport. Pending writes may already be partially sent.
pub trait Port {
    fn poll_open(&mut self) -> Poll<Result<()>>;
    fn poll_read(&mut self, out: &mut [u8]) -> Poll<Result<usize>>;
    fn poll_write(&mut self, bytes: &[u8]) -> Poll<Result<usize>>;
    fn close(&mut self);
    fn encrypted(&self) -> bool;
    fn binding(&self) -> (&str, u16);
    fn client_authenticated(&self) -> bool {
        false
    }
    fn next_deadline_ms(&self) -> Option<u64> {
        None
    }
    fn needs_poll(&self) -> bool {
        false
    }
}
/// A trusted credential resolver constructs this value from the exact logical
/// slot. Project documents and projections contain only the slot number.
pub enum Credentials {
    None,
    Bearer {
        slot: u16,
        token: Zeroizing<String>,
    },
    Basic {
        slot: u16,
        username: Zeroizing<String>,
        password: Zeroizing<String>,
    },
    ClientCertificate {
        slot: u16,
    },
}
impl Credentials {
    fn admits(&self, authentication: Authentication) -> bool {
        match (self, authentication) {
            (Self::None, Authentication::None) => true,
            (Self::Bearer { slot, .. }, Authentication::Bearer(expected))
            | (Self::Basic { slot, .. }, Authentication::Basic(expected))
            | (Self::ClientCertificate { slot }, Authentication::ClientCertificate(expected)) => {
                *slot != 0 && *slot == expected
            }
            _ => false,
        }
    }
    fn header(&self) -> Result<Zeroizing<String>> {
        match self {
            Self::None | Self::ClientCertificate { .. } => Ok(Zeroizing::new(String::new())),
            Self::Bearer { token, .. } => {
                if token.is_empty()
                    || token.len() > 1024
                    || token.bytes().any(|b| !(33..=126).contains(&b))
                {
                    return Err(Error::Denied);
                }
                authorization_header("Bearer", token)
            }
            Self::Basic {
                username, password, ..
            } => {
                if username.is_empty()
                    || username.contains(':')
                    || username.len() > 253
                    || password.len() > 1024
                    || username
                        .bytes()
                        .chain(password.bytes())
                        .any(|b| b < 32 || b == 127)
                {
                    return Err(Error::Denied);
                }
                let length = username
                    .len()
                    .checked_add(1)
                    .and_then(|n| n.checked_add(password.len()))
                    .ok_or(Error::Capacity)?;
                let mut pair = Zeroizing::new(String::new());
                pair.try_reserve_exact(length)
                    .map_err(|_| Error::Capacity)?;
                pair.push_str(username);
                pair.push(':');
                pair.push_str(password);
                let length = length
                    .checked_add(2)
                    .map(|n| n / 3)
                    .and_then(|n| n.checked_mul(4))
                    .ok_or(Error::Capacity)?;
                let mut encoded = Zeroizing::new(Vec::new());
                encoded
                    .try_reserve_exact(length)
                    .map_err(|_| Error::Capacity)?;
                encoded.resize(length, 0);
                let encoded =
                    Base64::encode(pair.as_bytes(), &mut encoded).map_err(|_| Error::Capacity)?;
                authorization_header("Basic", encoded)
            }
        }
    }
    fn mqtt(&self) -> Result<(Option<&str>, Option<&[u8]>)> {
        match self {
            Self::None | Self::ClientCertificate { .. } => Ok((None, None)),
            Self::Basic {
                username, password, ..
            } => {
                if username.is_empty()
                    || username.len() > 253
                    || password.len() > 1024
                    || username.contains('\0')
                {
                    return Err(Error::Denied);
                }
                Ok((Some(username), Some(password.as_bytes())))
            }
            Self::Bearer { .. } => Err(Error::Unavailable),
        }
    }
}
fn authorization_header(scheme: &str, value: &str) -> Result<Zeroizing<String>> {
    const PREFIX: &str = "Authorization: ";
    let length = PREFIX
        .len()
        .checked_add(scheme.len())
        .and_then(|n| n.checked_add(1))
        .and_then(|n| n.checked_add(value.len()))
        .and_then(|n| n.checked_add(2))
        .ok_or(Error::Capacity)?;
    let mut header = Zeroizing::new(String::new());
    header
        .try_reserve_exact(length)
        .map_err(|_| Error::Capacity)?;
    header.push_str(PREFIX);
    header.push_str(scheme);
    header.push(' ');
    header.push_str(value);
    header.push_str("\r\n");
    Ok(header)
}
enum Engine {
    Closed,
    Http(Box<http::Http>),
    WebSocket(Box<websocket::WebSocket>),
    Mqtt(Box<mqtt::Mqtt>),
    Tcp {
        frames: Frames,
        finished: Option<Value>,
    },
    Modbus {
        codec: ModbusClient,
        incoming: Zeroizing<Vec<u8>>,
        finished: Option<Value>,
    },
}
impl Engine {
    fn receive(&mut self, bytes: &[u8], queue: &mut Queue) -> Result<()> {
        match self {
            Self::Closed => Err(Error::Closed),
            Self::Http(h) => h.receive(bytes),
            Self::WebSocket(w) => w.receive(bytes, queue),
            Self::Mqtt(m) => m.receive(bytes, queue),
            Self::Tcp { frames, finished } => {
                frames.push(bytes).map_err(studio_error)?;
                if let Some(bytes) = frames.peek().map_err(studio_error)? {
                    *finished = Some(value::decode(bytes, false)?);
                    frames.consume().map_err(studio_error)?;
                }
                Ok(())
            }
            Self::Modbus {
                codec,
                incoming,
                finished,
            } => {
                buffer::append(incoming, bytes, 260)?;
                if let Some(n) = codec.frame_length(incoming).map_err(studio_error)? {
                    if incoming.len() > n {
                        return Err(Error::Protocol);
                    }
                    if incoming.len() == n {
                        *finished = Some(codec.response(incoming).map_err(studio_error)?);
                    }
                }
                Ok(())
            }
        }
    }
    fn take(&mut self) -> Option<Value> {
        match self {
            Self::Closed => None,
            Self::Http(h) => h.take(),
            Self::WebSocket(w) => w.take(),
            Self::Mqtt(m) => m.take(),
            Self::Tcp { finished, .. } | Self::Modbus { finished, .. } => finished.take(),
        }
    }
    fn ready(&self) -> bool {
        match self {
            Self::Http(h) => h.ready(),
            Self::WebSocket(w) => w.ready(),
            Self::Mqtt(m) => m.ready(),
            Self::Tcp { finished, .. } | Self::Modbus { finished, .. } => finished.is_some(),
            Self::Closed => false,
        }
    }
    fn eof(&mut self) -> Result<()> {
        match self {
            Self::Http(h) => h.eof(),
            _ => Err(Error::Closed),
        }
    }
    fn tick(&mut self, now: u64, queue: &mut Queue) -> Result<()> {
        match self {
            Self::Mqtt(m) => m.tick(now, queue),
            _ => Ok(()),
        }
    }
    fn sent(&mut self, complete: bool) {
        if complete && let Self::Mqtt(m) = self {
            m.sent_qos0();
        }
    }
    fn deadline(&self) -> Option<u64> {
        match self {
            Self::Mqtt(m) => m.next_deadline(),
            _ => None,
        }
    }
    fn buffered_work(&self) -> bool {
        match self {
            Self::WebSocket(w) => w.buffered_work(),
            Self::Mqtt(m) => m.buffered_work(),
            _ => false,
        }
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        match self {
            Self::Tcp { finished, .. } | Self::Modbus { finished, .. } => {
                if let Some(value) = finished {
                    value.erase();
                }
            }
            _ => {}
        }
    }
}
/// One operation on one admitted stream. There is intentionally no reconnect or
/// retry branch. The supervisor must reconcile Indeterminate before a new job.
pub struct Driver<P: Port> {
    port: P,
    engine: Engine,
    queue: Queue,
    deadline: u64,
    last: u64,
    mutation: bool,
    may_have_effect: bool,
    terminal: bool,
    repoll: bool,
}
impl<P: Port> Driver<P> {
    pub fn new(
        connection: &Connection,
        request: &Request,
        input: &Value,
        credentials: Credentials,
        now_ms: u64,
        mut port: P,
        seed: &mut [u8; 32],
    ) -> Result<Self> {
        let build = (|| {
            if request.connection != connection.id
                || request.timeout_ms == 0
                || request.timeout_ms > 60000
                || connection.port == 0
                || connection.host.is_empty()
                || connection.host.as_str().len() > 253
                || !connection
                    .host
                    .as_str()
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
                || connection.tls != port.encrypted()
                || !connection
                    .host
                    .as_str()
                    .eq_ignore_ascii_case(port.binding().0)
                || connection.port != port.binding().1
                || !connection.tls && !connection.allow_cleartext
                || !credentials.admits(connection.authentication)
            {
                return Err(Error::Denied);
            }
            if connection.authentication != Authentication::None && !connection.tls {
                return Err(Error::Denied);
            }
            if matches!(credentials, Credentials::ClientCertificate { .. })
                && !port.client_authenticated()
            {
                return Err(Error::Unavailable);
            }
            input.validate().map_err(|_| Error::Capacity)?;
            let mut authority = String::new();
            authority
                .try_reserve_exact(
                    connection
                        .host
                        .as_str()
                        .len()
                        .checked_add(6)
                        .ok_or(Error::Capacity)?,
                )
                .map_err(|_| Error::Capacity)?;
            write!(
                &mut authority,
                "{}:{}",
                connection.host.as_str(),
                connection.port
            )
            .map_err(|_| Error::Capacity)?;
            let mut queue = Queue::new();
            let engine = match (&request.kind, connection.transport) {
                (RequestKind::Http { method, path }, Transport::Http) => {
                    Engine::Http(Box::new(http::Http::new(
                        *method,
                        path.as_str(),
                        &authority,
                        &credentials,
                        input,
                        &mut queue,
                    )?))
                }
                (RequestKind::WebSocket { path, subscribe }, Transport::WebSocket) => {
                    Engine::WebSocket(Box::new(websocket::WebSocket::new(
                        path.as_str(),
                        &authority,
                        &credentials,
                        input,
                        *subscribe,
                        seed,
                        &mut queue,
                    )?))
                }
                (
                    RequestKind::Mqtt {
                        topic,
                        qos,
                        subscribe,
                        retain,
                    },
                    Transport::Mqtt311 | Transport::Mqtt5,
                ) => {
                    let client_id = format!(
                        "ogen-{:08x}-{:016x}",
                        request.id.0,
                        u64::from_le_bytes(seed[..8].try_into().map_err(|_| Error::Invalid)?)
                    );
                    Engine::Mqtt(Box::new(mqtt::Mqtt::new(
                        mqtt::Settings {
                            version5: connection.transport == Transport::Mqtt5,
                            topic: topic.as_str(),
                            qos: *qos,
                            subscribe: *subscribe,
                            retain: *retain,
                            client_id: &client_id,
                            now: now_ms,
                        },
                        input,
                        &credentials,
                        &mut queue,
                    )?))
                }
                (RequestKind::Tcp { framing }, Transport::Tcp) => {
                    if connection.authentication != Authentication::None
                        && !matches!(
                            connection.authentication,
                            Authentication::ClientCertificate(_)
                        )
                    {
                        return Err(Error::Unavailable);
                    }
                    let frames = Frames::new(*framing).map_err(studio_error)?;
                    if input != &Value::Null {
                        let payload = raw(input)?;
                        let wire = frame(*framing, &payload)?;
                        queue.push(wire, true, false)?;
                    }
                    Engine::Tcp {
                        frames,
                        finished: None,
                    }
                }
                (
                    RequestKind::Modbus {
                        unit,
                        function,
                        address,
                        count,
                    },
                    Transport::ModbusTcp,
                ) => {
                    if connection.authentication != Authentication::None
                        && !matches!(
                            connection.authentication,
                            Authentication::ClientCertificate(_)
                        )
                    {
                        return Err(Error::Unavailable);
                    }
                    let codec = ModbusClient::new(
                        u16::from_le_bytes([seed[0], seed[1]]),
                        *unit,
                        *function,
                        *address,
                        *count,
                        input,
                    )
                    .map_err(studio_error)?;
                    queue.push(codec.wire().to_vec(), codec.mutation(), false)?;
                    Engine::Modbus {
                        codec,
                        incoming: Zeroizing::new(Vec::new()),
                        finished: None,
                    }
                }
                _ => return Err(Error::Invalid),
            };
            let deadline = now_ms
                .checked_add(u64::from(request.timeout_ms))
                .ok_or(Error::Invalid)?;
            Ok((engine, queue, deadline))
        })();
        seed.zeroize();
        match build {
            Ok((engine, queue, deadline)) => Ok(Self {
                port,
                engine,
                queue,
                deadline,
                last: now_ms,
                mutation: request.mutation(),
                may_have_effect: false,
                terminal: false,
                repoll: true,
            }),
            Err(error) => {
                port.close();
                Err(error)
            }
        }
    }
    pub fn poll(&mut self, now_ms: u64) -> Poll<Result<Value>> {
        if self.terminal {
            return Poll::Ready(Err(Error::Closed));
        }
        self.repoll = false;
        if now_ms < self.last {
            return self.fail(Error::Denied);
        }
        self.last = now_ms;
        if now_ms >= self.deadline {
            return self.fail(Error::Timeout);
        }
        match self.port.poll_open() {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(Err(error)) => return self.fail(error),
            Poll::Ready(Ok(())) => {}
        }
        if let Err(e) = self.engine.tick(now_ms, &mut self.queue) {
            return self.fail(e);
        }
        if let Err(e) = self.engine.receive(&[], &mut self.queue) {
            return self.fail(e);
        }
        if let Some((bytes, effect)) = self.queue.front() {
            let n = bytes.len().min(POLL_BYTES);
            if effect && self.mutation {
                self.may_have_effect = true;
            }
            match self.port.poll_write(&bytes[..n]) {
                Poll::Pending => {}
                Poll::Ready(Err(error)) => return self.fail(error),
                Poll::Ready(Ok(n)) => match self.queue.sent(n) {
                    Ok(done) => {
                        self.engine.sent(done);
                        self.repoll = true;
                    }
                    Err(error) => return self.fail(error),
                },
            }
        }
        // A parser receipt is returned after mandatory protocol ACKs are flushed.
        if self.queue.empty()
            && let Some(value) = self.engine.take()
        {
            return self.finish(value);
        }
        if self.engine.ready() {
            return Poll::Pending;
        }
        let mut scratch = Zeroizing::new([0; POLL_BYTES]);
        match self.port.poll_read(scratch.as_mut()) {
            Poll::Pending => {}
            Poll::Ready(Err(error)) => return self.fail(error),
            Poll::Ready(Ok(0)) => {
                if let Err(error) = self.engine.eof() {
                    return self.fail(error);
                }
            }
            Poll::Ready(Ok(n)) => {
                self.repoll = true;
                if n > POLL_BYTES {
                    return self.fail(Error::Protocol);
                }
                if let Err(error) = self.engine.receive(&scratch[..n], &mut self.queue) {
                    return self.fail(error);
                }
            }
        }
        if self.queue.empty()
            && let Some(value) = self.engine.take()
        {
            return self.finish(value);
        }
        Poll::Pending
    }
    fn clear(&mut self) {
        self.port.close();
        self.terminal = true;
        self.engine = Engine::Closed;
        self.queue = Queue::new();
    }
    fn finish(&mut self, value: Value) -> Poll<Result<Value>> {
        self.clear();
        Poll::Ready(Ok(value))
    }
    fn fail(&mut self, error: Error) -> Poll<Result<Value>> {
        self.clear();
        Poll::Ready(Err(if self.may_have_effect {
            Error::Indeterminate
        } else {
            error
        }))
    }
    pub fn cancel(&mut self) -> Error {
        self.clear();
        if self.may_have_effect {
            Error::Indeterminate
        } else {
            Error::Closed
        }
    }
    pub fn next_deadline_ms(&self) -> Option<u64> {
        if self.terminal {
            None
        } else {
            if self.repoll || self.port.needs_poll() || self.engine.buffered_work() {
                return Some(self.last);
            }
            Some(
                self.engine
                    .deadline()
                    .into_iter()
                    .chain(self.port.next_deadline_ms())
                    .fold(self.deadline, u64::min),
            )
        }
    }
    pub fn may_have_effect(&self) -> bool {
        self.may_have_effect
    }
}
impl<P: Port> Drop for Driver<P> {
    fn drop(&mut self) {
        self.port.close();
    }
}
fn raw(value: &Value) -> Result<Zeroizing<Vec<u8>>> {
    match value {
        Value::Text(s) => {
            if s.len() > MESSAGE_BYTES {
                return Err(Error::Capacity);
            }
            Ok(Zeroizing::new(s.as_bytes().to_vec()))
        }
        Value::Array(a) => {
            if a.len() > MESSAGE_BYTES {
                return Err(Error::Capacity);
            }
            Ok(Zeroizing::new(
                a.iter()
                    .map(|v| {
                        if let Value::Integer(i) = v {
                            u8::try_from(*i).map_err(|_| Error::Invalid)
                        } else {
                            Err(Error::Invalid)
                        }
                    })
                    .collect::<Result<_>>()?,
            ))
        }
        _ => value::encode(value),
    }
}
fn frame(framing: Framing, payload: &[u8]) -> Result<Vec<u8>> {
    if payload.len() > MESSAGE_BYTES {
        return Err(Error::Capacity);
    }
    let mut wire = Vec::new();
    match framing {
        Framing::Fixed(n) => {
            if payload.len() != usize::from(n) {
                return Err(Error::Invalid);
            }
            wire.extend_from_slice(payload);
        }
        Framing::Delimited(b) => {
            if payload.contains(&b) {
                return Err(Error::Invalid);
            }
            wire.extend_from_slice(payload);
            wire.push(b);
        }
        Framing::LengthPrefixed {
            bytes,
            little_endian,
        } => {
            if !matches!(bytes, 1 | 2 | 4)
                || payload.is_empty()
                || payload.len() as u64 >= (1u64 << (u32::from(bytes) * 8))
            {
                return Err(Error::Invalid);
            }
            let n = (payload.len() as u32).to_le_bytes();
            if little_endian {
                wire.extend_from_slice(&n[..usize::from(bytes)]);
            } else {
                wire.extend(n[..usize::from(bytes)].iter().rev());
            }
            wire.extend_from_slice(payload);
        }
    }
    Ok(wire)
}
fn studio_error(error: gen_studio::Error) -> Error {
    match error {
        gen_studio::Error::Capacity => Error::Capacity,
        gen_studio::Error::Denied => Error::Denied,
        _ => Error::Protocol,
    }
}
