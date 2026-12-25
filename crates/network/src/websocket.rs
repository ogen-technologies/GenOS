//! One service-owned WSS session on an already admitted shared TCP stream.
//! Read/write TLS futures survive Pending; only terminal cancellation drops
//! them. All allocation belongs to construction/handshake, never IRQ or UI.
pub mod wire;
use crate::{Connection, Error, Provider, TlsConfig, TlsConnection, TlsContext};
use alloc::{boxed::Box, rc::Rc, string::String, vec};
use core::{
    cell::RefCell,
    future::{Future, poll_fn},
    pin::Pin,
    task::{Context, Poll, Waker},
};
use embedded_io_async::{ErrorType, Read, Write};
use embedded_websocket::{WebSocketClient, WebSocketOptions, WebSocketSendMessageType as Send};
use gen_hal::services::NetworkDevice;
use rand_chacha::ChaCha20Rng;
use rand_core::{RngCore, SeedableRng};
pub use wire::MESSAGE_BYTES;
use zeroize::{Zeroize, Zeroizing};
pub const PATH: &str = "/sockets/push";
pub const ORIGIN: &str = "https://ogen.os";

pub struct Endpoint<'a> {
    pub host: &'a str,
    pub port: u16,
    pub origin: &'a str,
    pub root: &'a [u8],
    pub utc: u64,
    pub bearer: &'a str,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Close {
    pub code: Option<u16>,
}
struct OwnedEndpoint {
    host: String,
    authority: String,
    root: alloc::vec::Vec<u8>,
    utc: u64,
    bearer: Zeroizing<String>,
}
impl OwnedEndpoint {
    fn new(e: Endpoint<'_>) -> Result<Self, Error> {
        if e.host.is_empty()
            || e.host.len() > 253
            || !e
                .host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
            || e.port == 0
            || e.origin != ORIGIN
            || e.root.is_empty()
            || e.root.len() > 8192
            || e.utc < 1_700_000_000
            || e.bearer.len() != 64
            || !e
                .bearer
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(Error::Configuration);
        }
        Ok(Self {
            host: e.host.into(),
            authority: if e.port == 443 {
                e.host.into()
            } else {
                alloc::format!("{}:{}", e.host, e.port)
            },
            root: e.root.into(),
            utc: e.utc,
            bearer: Zeroizing::new(e.bearer.into()),
        })
    }
}
struct Control {
    kind: Send,
    bytes: [u8; 125],
    len: usize,
    close: Option<Close>,
    initiate: bool,
}
impl Control {
    fn new(kind: Send, bytes: &[u8], close: Option<Close>) -> Result<Self, Error> {
        if bytes.len() > 125 {
            return Err(Error::Capacity);
        }
        let mut result = Self {
            kind,
            bytes: [0; 125],
            len: bytes.len(),
            close,
            initiate: false,
        };
        result.bytes[..bytes.len()].copy_from_slice(bytes);
        Ok(result)
    }
}
impl Drop for Control {
    fn drop(&mut self) {
        self.bytes.zeroize();
    }
}
struct Flow {
    tx: [u8; MESSAGE_BYTES],
    tx_len: Option<usize>,
    rx: [u8; MESSAGE_BYTES],
    rx_len: Option<usize>,
    control: [Option<Control>; 4],
    connected: bool,
    closing: bool,
    cancelled: bool,
    repoll: bool,
    pong: Option<([u8; 125], usize)>,
    peer_close: Option<Close>,
    close_at_ms: Option<u64>,
    writing: bool,
}
impl Flow {
    fn new() -> Self {
        Self {
            tx: [0; MESSAGE_BYTES],
            tx_len: None,
            rx: [0; MESSAGE_BYTES],
            rx_len: None,
            control: core::array::from_fn(|_| None),
            connected: false,
            closing: false,
            cancelled: false,
            repoll: false,
            pong: None,
            peer_close: None,
            close_at_ms: None,
            writing: false,
        }
    }
    fn queue_control(&mut self, value: Control) -> Result<(), Error> {
        let slot = self
            .control
            .iter_mut()
            .find(|s| s.is_none())
            .ok_or(Error::Capacity)?;
        *slot = Some(value);
        self.repoll = true;
        Ok(())
    }
    fn clear(&mut self) {
        self.tx.zeroize();
        self.rx.zeroize();
        self.tx_len = None;
        self.rx_len = None;
        self.control = core::array::from_fn(|_| None);
        if let Some((mut bytes, _)) = self.pong.take() {
            bytes.zeroize();
        }
        self.connected = false;
        self.peer_close = None;
        self.close_at_ms = None;
        self.writing = false;
    }
}
impl Drop for Flow {
    fn drop(&mut self) {
        self.clear();
    }
}
type SharedFlow = Rc<RefCell<Flow>>;
type Codec = WebSocketClient<ChaCha20Rng>;
type Job = Pin<Box<dyn Future<Output = Result<Close, Error>>>>;
pub struct Task {
    future: Option<Job>,
    flow: SharedFlow,
    result: Option<Result<Close, Error>>,
    deadline: Box<dyn Fn() -> Result<Option<u64>, Error>>,
    clock: fn() -> u64,
}
impl Task {
    pub fn tls<D: NetworkDevice + 'static>(
        connection: Connection<D>,
        endpoint: Endpoint<'_>,
        seed: &mut [u8; 32],
    ) -> Result<Self, Error> {
        let owned = match OwnedEndpoint::new(endpoint) {
            Ok(e) => e,
            Err(e) => {
                seed.zeroize();
                return Err(e);
            }
        };
        let mut random = ChaCha20Rng::from_seed(*seed);
        seed.zeroize();
        let mut tls_seed = Zeroizing::new([0; 32]);
        random.fill_bytes(tls_seed.as_mut());
        let codec = Rc::new(RefCell::new(WebSocketClient::new_client(random)));
        let flow = Rc::new(RefCell::new(Flow::new()));
        let io = flow.clone();
        let network = connection.network();
        let clock = connection.clock_fn();
        let deadline = Box::new(move || network.next_deadline_ms().map_err(|_| Error::Closed));
        let future = Box::pin(async move {
            let mut connection = connection;
            connection.connected().await?;
            let provider = Provider::new(&owned.root, owned.utc, &mut tls_seed)?;
            let mut provider = provider;
            let mut read = Zeroizing::new(vec![0; 18_432]);
            let mut write = Zeroizing::new(vec![0; 18_432]);
            let settings = TlsConfig::new().with_server_name(&owned.host);
            let mut tls = TlsConnection::new(SharedIo::new(connection), &mut read, &mut write);
            tls.open(TlsContext::new(&settings, &mut provider))
                .await
                .map_err(|_| Error::Tls)?;
            let mut incoming = Zeroizing::new(vec![0; wire::WIRE_BYTES]);
            let prefix = handshake(&mut tls, &owned, &codec, &mut incoming).await?;
            io.try_borrow_mut().map_err(|_| Error::Device)?.connected = true;
            let (mut reader, mut writer) = tls.split();
            let mut read = core::pin::pin!(receive_loop(
                &mut reader,
                &codec,
                &io,
                &mut incoming,
                prefix
            ));
            let mut write = core::pin::pin!(send_loop(&mut writer, &codec, &io));
            // The sibling future is cancelled only when the whole connection
            // becomes terminal. A pending TLS record read is never restarted
            // just to send a hello, ACK, Ping/Pong or close reply.
            poll_fn(|cx| {
                if let Poll::Ready(result) = read.as_mut().poll(cx) {
                    return Poll::Ready(result);
                }
                write.as_mut().poll(cx)
            })
            .await
        });
        Ok(Self {
            future: Some(future),
            flow,
            result: None,
            deadline,
            clock,
        })
    }
    pub fn connected(&self) -> bool {
        self.result.is_none()
            && self
                .flow
                .try_borrow()
                .is_ok_and(|f| f.connected && !f.closing)
    }
    pub fn send(&mut self, text: &str) -> Result<(), Error> {
        if self.result.is_some() {
            return Err(Error::Closed);
        }
        let mut f = self.flow.try_borrow_mut().map_err(|_| Error::Device)?;
        if f.cancelled || f.closing {
            return Err(Error::Closed);
        }
        if text.len() > MESSAGE_BYTES || f.tx_len.is_some() {
            return Err(Error::Capacity);
        }
        f.tx[..text.len()].copy_from_slice(text.as_bytes());
        f.tx_len = Some(text.len());
        f.repoll = true;
        Ok(())
    }
    pub fn ping(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if self.result.is_some() {
            return Err(Error::Closed);
        }
        let mut f = self.flow.try_borrow_mut().map_err(|_| Error::Device)?;
        if f.cancelled || f.closing {
            return Err(Error::Closed);
        }
        f.queue_control(Control::new(Send::Ping, bytes, None)?)
    }
    pub fn outbound_idle(&self) -> bool {
        self.flow.try_borrow().is_ok_and(|f| {
            f.tx_len.is_none() && !f.writing && f.control.iter().all(Option::is_none)
        })
    }
    /// A close exchange has one independent absolute deadline, without an idle
    /// heartbeat timer. Restrictive cancellation can still withdraw immediately.
    pub fn close(&mut self, code: u16) -> Result<(), Error> {
        wire::close_code(&code.to_be_bytes())?;
        let mut f = self.flow.try_borrow_mut().map_err(|_| Error::Device)?;
        if self.result.is_some() || !f.connected || f.cancelled || f.closing {
            return Err(Error::Closed);
        }
        let mut control = Control::new(Send::CloseReply, &code.to_be_bytes(), None)?;
        control.initiate = true;
        f.closing = true;
        f.close_at_ms = Some((self.clock)().saturating_add(5_000));
        f.tx.zeroize();
        f.tx_len = None;
        f.control = core::array::from_fn(|_| None);
        f.queue_control(control)
    }
    pub fn pong(&mut self, out: &mut [u8]) -> Result<Option<usize>, Error> {
        let mut f = self.flow.try_borrow_mut().map_err(|_| Error::Device)?;
        let Some((bytes, len)) = f.pong.as_ref() else {
            return Ok(None);
        };
        if out.len() < *len {
            return Err(Error::Capacity);
        }
        out[..*len].copy_from_slice(&bytes[..*len]);
        let n = *len;
        if let Some((mut bytes, _)) = f.pong.take() {
            bytes.zeroize();
        }
        Ok(Some(n))
    }
    pub fn receive(&mut self, out: &mut [u8]) -> Result<Option<usize>, Error> {
        if let Some(Err(e)) = self.result {
            return Err(e);
        }
        let mut f = self.flow.try_borrow_mut().map_err(|_| Error::Device)?;
        if f.cancelled {
            return Err(Error::Closed);
        }
        let Some(n) = f.rx_len else {
            return Ok(None);
        };
        if out.len() < n {
            return Err(Error::Capacity);
        }
        out[..n].copy_from_slice(&f.rx[..n]);
        f.rx[..n].zeroize();
        f.rx_len = None;
        f.repoll = true;
        Ok(Some(n))
    }
    pub fn next_deadline_ms(&self) -> Result<Option<u64>, Error> {
        if self.result.is_some() {
            return Ok(None);
        }
        if self.flow.try_borrow().map_err(|_| Error::Device)?.repoll {
            return Ok(Some((self.clock)()));
        }
        let close = self
            .flow
            .try_borrow()
            .map_err(|_| Error::Device)?
            .close_at_ms;
        Ok(match ((self.deadline)()?, close) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        })
    }
    pub fn poll(&mut self) -> Option<Result<Close, Error>> {
        let timed_out = self
            .flow
            .try_borrow()
            .is_ok_and(|f| f.close_at_ms.is_some_and(|at| (self.clock)() >= at));
        if self.result.is_none() && timed_out {
            let peer = self.flow.try_borrow().ok().and_then(|f| f.peer_close);
            self.future = None;
            self.result = Some(peer.ok_or(Error::Timeout));
            self.clear();
        }
        if let Ok(mut f) = self.flow.try_borrow_mut() {
            f.repoll = false;
        }
        if let Some(future) = &mut self.future
            && let Poll::Ready(result) = future
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
        {
            // The authenticated peer's terminal status remains meaningful if
            // its transport vanishes before our close reply is acknowledged.
            // In particular 4003 must never become a retryable generic TLS error.
            let peer_close = self.flow.try_borrow().ok().and_then(|f| f.peer_close);
            self.future = None;
            self.result = Some(if result.is_err() {
                peer_close.map_or(result, Ok)
            } else {
                result
            });
            self.clear();
        }
        if self.result.is_none()
            && let Ok(mut f) = self.flow.try_borrow_mut()
            && f.peer_close.is_some()
            && f.close_at_ms.is_none()
        {
            f.close_at_ms = Some((self.clock)().saturating_add(5_000));
        }
        self.result
    }
    fn clear(&mut self) {
        if let Ok(mut f) = self.flow.try_borrow_mut() {
            f.clear();
            f.cancelled = true;
        }
    }
    pub fn cancel(&mut self) {
        self.future = None;
        self.result = Some(Err(Error::Closed));
        self.clear();
    }
}
impl Drop for Task {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// A cloned handle is not a cloned Connection: only the last Rc owns/drops the
/// single stream. Each primitive TCP poll borrows synchronously, returns before
/// await, and is cancellation-safe (no byte is consumed on Pending).
struct SharedIo<D: NetworkDevice>(Rc<RefCell<Connection<D>>>);
impl<D: NetworkDevice> SharedIo<D> {
    fn new(connection: Connection<D>) -> Self {
        Self(Rc::new(RefCell::new(connection)))
    }
}
impl<D: NetworkDevice> Clone for SharedIo<D> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
impl<D: NetworkDevice> ErrorType for SharedIo<D> {
    type Error = Error;
}
impl<D: NetworkDevice> Read for SharedIo<D> {
    async fn read(&mut self, out: &mut [u8]) -> Result<usize, Error> {
        poll_fn(|cx| {
            let Ok(mut io) = self.0.try_borrow_mut() else {
                return Poll::Pending;
            };
            let mut read = core::pin::pin!(io.read(out));
            read.as_mut().poll(cx)
        })
        .await
    }
}
impl<D: NetworkDevice> Write for SharedIo<D> {
    async fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        poll_fn(|cx| {
            let Ok(mut io) = self.0.try_borrow_mut() else {
                return Poll::Pending;
            };
            let mut write = core::pin::pin!(io.write(bytes));
            write.as_mut().poll(cx)
        })
        .await
    }
    async fn flush(&mut self) -> Result<(), Error> {
        poll_fn(|cx| {
            let Ok(mut io) = self.0.try_borrow_mut() else {
                return Poll::Pending;
            };
            let mut flush = core::pin::pin!(io.flush());
            flush.as_mut().poll(cx)
        })
        .await
    }
}

async fn handshake<T: Read + Write>(
    io: &mut T,
    e: &OwnedEndpoint,
    codec: &Rc<RefCell<Codec>>,
    buffer: &mut [u8],
) -> Result<usize, Error> {
    let authorization = Zeroizing::new(alloc::format!(
        "Authorization: Bearer {}",
        e.bearer.as_str()
    ));
    let options = WebSocketOptions {
        path: PATH,
        host: &e.authority,
        origin: ORIGIN,
        sub_protocols: None,
        additional_headers: Some(&[authorization.as_str()]),
    };
    let (n, key) = codec
        .try_borrow_mut()
        .map_err(|_| Error::Device)?
        .client_connect(&options, buffer)
        .map_err(|_| Error::Protocol)?;
    io.write_all(&buffer[..n]).await.map_err(|_| Error::Tls)?;
    io.flush().await.map_err(|_| Error::Tls)?;
    buffer[..n].zeroize();
    let mut used = 0;
    loop {
        if let Some(end) = buffer[..used]
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .map(|n| n + 4)
        {
            wire::upgrade(&buffer[..end])?;
            let (consumed, protocol) = codec
                .try_borrow_mut()
                .map_err(|_| Error::Device)?
                .client_accept(&key, &buffer[..end])
                .map_err(|_| Error::Protocol)?;
            if consumed != end || protocol.is_some() {
                return Err(Error::Protocol);
            }
            buffer.copy_within(end..used, 0);
            buffer[used - end..used].zeroize();
            return Ok(used - end);
        }
        if used == wire::HEADER_BYTES {
            return Err(Error::Capacity);
        }
        let n = io
            .read(&mut buffer[used..wire::HEADER_BYTES])
            .await
            .map_err(|_| Error::Tls)?;
        if n == 0 {
            return Err(Error::Closed);
        }
        used += n;
    }
}
async fn yield_work(flow: &SharedFlow) {
    let mut first = true;
    poll_fn(|_| {
        if first {
            first = false;
            if let Ok(mut f) = flow.try_borrow_mut() {
                f.repoll = true;
            }
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await
}
async fn receive_loop<T: Read>(
    io: &mut T,
    codec: &Rc<RefCell<Codec>>,
    flow: &SharedFlow,
    buffer: &mut [u8],
    mut used: usize,
) -> Result<Close, Error> {
    let mut message = wire::Message::default();
    loop {
        poll_fn(|_| match flow.try_borrow() {
            Ok(f) if f.cancelled => Poll::Ready(Err(Error::Closed)),
            Ok(f) if f.rx_len.is_none() => Poll::Ready(Ok(())),
            _ => Poll::Pending,
        })
        .await?;
        let frame = loop {
            if let Some(frame) = wire::header(&buffer[..used])?
                && used >= frame.start + frame.len
            {
                break frame;
            }
            let n = io.read(&mut buffer[used..]).await.map_err(|_| Error::Tls)?;
            if n == 0 {
                return Err(Error::Closed);
            }
            used += n;
        };
        message.admit(frame)?;
        let end = frame.start + frame.len;
        {
            let mut f = flow.try_borrow_mut().map_err(|_| Error::Device)?;
            if f.cancelled {
                return Err(Error::Closed);
            }
            let mut ws = codec.try_borrow_mut().map_err(|_| Error::Device)?;
            if matches!(frame.opcode, 0 | 1) {
                let result = ws
                    .read(&buffer[..end], &mut f.rx[message.len..])
                    .map_err(|_| Error::Protocol)?;
                if result.len_from != end || result.len_to != frame.len {
                    return Err(Error::Protocol);
                }
                message.len += result.len_to;
                if frame.fin {
                    core::str::from_utf8(&f.rx[..message.len]).map_err(|_| Error::Protocol)?;
                    f.rx_len = Some(message.len);
                    message.reset();
                }
            } else {
                let payload = &buffer[frame.start..end];
                let mut control = Zeroizing::new([0; 125]);
                let result = ws
                    .read(&buffer[..end], &mut control[..])
                    .map_err(|_| Error::Protocol)?;
                if result.len_from != end || result.len_to != payload.len() {
                    return Err(Error::Protocol);
                }
                match frame.opcode {
                    9 => f.queue_control(Control::new(Send::Pong, payload, None)?)?,
                    10 => {
                        let mut bytes = [0; 125];
                        bytes[..payload.len()].copy_from_slice(payload);
                        if let Some((mut old, _)) = f.pong.take() {
                            old.zeroize();
                        }
                        f.pong = Some((bytes, payload.len()));
                    }
                    8 => {
                        let close = Close {
                            code: wire::close_code(payload)?,
                        };
                        f.closing = true;
                        f.peer_close = Some(close);
                        if result.message_type
                            == embedded_websocket::WebSocketReceiveMessageType::CloseCompleted
                        {
                            return Ok(close);
                        }
                        f.tx.zeroize();
                        f.tx_len = None;
                        f.control = core::array::from_fn(|_| None);
                        f.queue_control(Control::new(Send::CloseReply, payload, Some(close))?)?;
                    }
                    _ => return Err(Error::Protocol),
                }
                control.zeroize();
            }
        }
        buffer.copy_within(end..used, 0);
        buffer[used - end..used].zeroize();
        used -= end;
        if frame.opcode == 8 {
            return poll_fn(|_| Poll::Pending).await;
        }
        yield_work(flow).await;
    }
}

async fn send_loop<T: Write>(
    io: &mut T,
    codec: &Rc<RefCell<Codec>>,
    flow: &SharedFlow,
) -> Result<Close, Error> {
    let mut buffer = Zeroizing::new(vec![0; wire::WIRE_BYTES]);
    loop {
        let (n, close) = poll_fn(|_| {
            let Ok(mut f) = flow.try_borrow_mut() else {
                return Poll::Pending;
            };
            if f.cancelled {
                return Poll::Ready(Err(Error::Closed));
            }
            let Ok(mut ws) = codec.try_borrow_mut() else {
                return Poll::Pending;
            };
            if let Some(control) = f.control[0].take() {
                f.control.rotate_left(1);
                f.writing = true;
                if control.initiate {
                    let code = u16::from_be_bytes([control.bytes[0], control.bytes[1]]);
                    return Poll::Ready(
                        ws.close(
                            embedded_websocket::WebSocketCloseStatusCode::Custom(code),
                            None,
                            &mut buffer,
                        )
                        .map(|n| (n, None))
                        .map_err(|_| Error::Protocol),
                    );
                }
                // Upstream permits write() in Open/CloseReceived, while RFC
                // still requires Pong before our peer acknowledges CloseSent.
                // This narrow encoder state override cannot reopen the session.
                let close_sent = ws.state == embedded_websocket::WebSocketState::CloseSent;
                if close_sent && control.kind == Send::Pong {
                    ws.state = embedded_websocket::WebSocketState::Open;
                }
                let result = ws
                    .write(
                        control.kind,
                        true,
                        &control.bytes[..control.len],
                        &mut buffer,
                    )
                    .map(|n| (n, control.close))
                    .map_err(|_| Error::Protocol);
                if close_sent {
                    ws.state = embedded_websocket::WebSocketState::CloseSent;
                }
                return Poll::Ready(result);
            }
            if let Some(n) = f.tx_len.take() {
                f.writing = true;
                let result = ws
                    .write(Send::Text, true, &f.tx[..n], &mut buffer)
                    .map(|n| (n, None))
                    .map_err(|_| Error::Protocol);
                f.tx[..n].zeroize();
                return Poll::Ready(result);
            }
            Poll::Pending
        })
        .await?;
        io.write_all(&buffer[..n]).await.map_err(|_| Error::Tls)?;
        io.flush().await.map_err(|_| Error::Tls)?;
        flow.try_borrow_mut().map_err(|_| Error::Device)?.writing = false;
        buffer[..n].zeroize();
        if let Some(close) = close {
            return Ok(close);
        }
        yield_work(flow).await;
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use alloc::{collections::VecDeque, vec::Vec};
    use core::cell::Cell;
    #[derive(Default)]
    struct Wire {
        incoming: VecDeque<u8>,
        outgoing: Vec<u8>,
        reads: usize,
        write_blocked: bool,
        write_failed: bool,
    }
    #[derive(Clone)]
    struct Io(Rc<RefCell<Wire>>);
    impl ErrorType for Io {
        type Error = Error;
    }
    impl Read for Io {
        async fn read(&mut self, out: &mut [u8]) -> Result<usize, Error> {
            self.0.borrow_mut().reads += 1;
            poll_fn(|_| {
                let mut wire = self.0.borrow_mut();
                if wire.incoming.is_empty() {
                    return Poll::Pending;
                }
                let n = out.len().min(3).min(wire.incoming.len());
                for value in &mut out[..n] {
                    *value = wire.incoming.pop_front().unwrap();
                }
                Poll::Ready(Ok(n))
            })
            .await
        }
    }
    impl Write for Io {
        async fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
            poll_fn(|_| {
                let mut wire = self.0.borrow_mut();
                if wire.write_failed {
                    return Poll::Ready(Err(Error::Closed));
                }
                if wire.write_blocked {
                    return Poll::Pending;
                }
                let n = bytes.len().min(5);
                wire.outgoing.extend_from_slice(&bytes[..n]);
                Poll::Ready(Ok(n))
            })
            .await
        }
        async fn flush(&mut self) -> Result<(), Error> {
            Ok(())
        }
    }
    fn open_task(wire: Rc<RefCell<Wire>>) -> Task {
        let flow = Rc::new(RefCell::new(Flow::new()));
        flow.borrow_mut().connected = true;
        let shared = flow.clone();
        let codec = Rc::new(RefCell::new(WebSocketClient::new_client(
            ChaCha20Rng::from_seed([0x72; 32]),
        )));
        codec.borrow_mut().state = embedded_websocket::WebSocketState::Open;
        let future = Box::pin(async move {
            let mut input = Io(wire.clone());
            let mut output = Io(wire);
            let mut buffer = Zeroizing::new(vec![0; wire::WIRE_BYTES]);
            let mut read =
                core::pin::pin!(receive_loop(&mut input, &codec, &shared, &mut buffer, 0));
            let mut write = core::pin::pin!(send_loop(&mut output, &codec, &shared));
            poll_fn(|cx| {
                if let Poll::Ready(r) = read.as_mut().poll(cx) {
                    return Poll::Ready(r);
                }
                if let Poll::Ready(r) = write.as_mut().poll(cx) {
                    return Poll::Ready(r);
                }
                Poll::Pending
            })
            .await
        });
        Task {
            future: Some(future),
            flow,
            result: None,
            deadline: Box::new(|| Ok(None)),
            clock: || 9,
        }
    }
    fn server_frame(opcode: u8, fin: bool, payload: &[u8]) -> Vec<u8> {
        let mut wire = Vec::new();
        wire.push(opcode | if fin { 128 } else { 0 });
        if payload.len() < 126 {
            wire.push(payload.len() as u8);
        } else {
            wire.push(126);
            wire.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        }
        wire.extend_from_slice(payload);
        wire
    }
    fn feed(wire: &Rc<RefCell<Wire>>, bytes: &[u8]) {
        wire.borrow_mut().incoming.extend(bytes);
    }
    #[test]
    fn pending_reads_survive_outbound_messages_and_wire_buffers_cannot_be_overwritten() {
        let wire = Rc::new(RefCell::new(Wire::default()));
        let mut t = open_task(wire.clone());
        assert_eq!(t.poll(), None);
        assert_eq!(wire.borrow().reads, 1);
        wire.borrow_mut().write_blocked = true;
        t.send("first").unwrap();
        t.poll();
        t.send("second").unwrap();
        assert_eq!(t.send("third"), Err(Error::Capacity));
        for _ in 0..8 {
            assert_eq!(t.poll(), None);
        }
        assert_eq!(wire.borrow().reads, 1);
        wire.borrow_mut().write_blocked = false;
        for _ in 0..4 {
            assert_eq!(t.poll(), None);
        }
        let bytes = &wire.borrow().outgoing;
        let mut server = embedded_websocket::WebSocketServer::new_server();
        server.state = embedded_websocket::WebSocketState::Open;
        let mut out = [0; 32];
        let first = server.read(bytes, &mut out).unwrap();
        assert_eq!(&out[..first.len_to], b"first");
        let second = server.read(&bytes[first.len_from..], &mut out).unwrap();
        assert_eq!(&out[..second.len_to], b"second");
        assert_eq!(bytes[1] & 128, 128);
        assert_eq!(wire.borrow().reads, 1);
        assert_eq!(t.next_deadline_ms(), Ok(None));
    }
    #[test]
    fn fragmented_utf8_interleaved_ping_pong_and_auth_denial_close_are_exact() {
        let wire = Rc::new(RefCell::new(Wire::default()));
        let mut t = open_task(wire.clone());
        feed(&wire, &server_frame(1, false, b"E\xc3"));
        feed(&wire, &server_frame(9, true, b"nonce"));
        feed(&wire, &server_frame(0, true, b"\xa9"));
        let mut out = [0; 32];
        for _ in 0..8 {
            t.poll();
            if t.flow.borrow().rx_len.is_some() {
                break;
            }
        }
        assert_eq!(t.receive(&mut [0; 1]), Err(Error::Capacity));
        assert_eq!(t.receive(&mut out), Ok(Some(3)));
        assert_eq!(&out[..3], "Eé".as_bytes());
        assert!(t.flow.borrow().rx.iter().all(|b| *b == 0));
        let mut server = embedded_websocket::WebSocketServer::new_server();
        server.state = embedded_websocket::WebSocketState::Open;
        let response = server.read(&wire.borrow().outgoing, &mut out).unwrap();
        assert_eq!(
            response.message_type,
            embedded_websocket::WebSocketReceiveMessageType::Pong
        );
        assert_eq!(&out[..5], b"nonce");
        feed(&wire, &server_frame(10, true, b"receipt"));
        for _ in 0..3 {
            t.poll();
        }
        assert_eq!(t.pong(&mut out), Ok(Some(7)));
        assert_eq!(&out[..7], b"receipt");
        feed(&wire, &server_frame(8, true, &4003u16.to_be_bytes()));
        let mut closed = None;
        for _ in 0..4 {
            closed = t.poll();
            if closed.is_some() {
                break;
            }
        }
        assert_eq!(closed, Some(Ok(Close { code: Some(4003) })));
        assert!(!t.connected());
        assert_eq!(t.send("late"), Err(Error::Closed));
    }
    #[test]
    fn invalid_payload_and_cancellation_retire_all_owned_plaintext() {
        for invalid in [
            server_frame(1, true, b"\xff"),
            server_frame(0, true, b"unexpected"),
            vec![0x09, 0],
        ] {
            let wire = Rc::new(RefCell::new(Wire::default()));
            let mut t = open_task(wire.clone());
            t.send("private outbound").unwrap();
            let retained = t.flow.clone();
            feed(&wire, &invalid);
            assert_eq!(t.poll(), Some(Err(Error::Protocol)));
            assert!(
                retained
                    .borrow()
                    .tx
                    .iter()
                    .chain(retained.borrow().rx.iter())
                    .all(|b| *b == 0)
            );
        }
        let wire = Rc::new(RefCell::new(Wire::default()));
        let mut t = open_task(wire.clone());
        let retained = t.flow.clone();
        feed(&wire, &server_frame(1, false, b"private partial"));
        t.poll();
        t.send("private pending").unwrap();
        t.cancel();
        assert_eq!(t.poll(), Some(Err(Error::Closed)));
        assert!(
            retained
                .borrow()
                .tx
                .iter()
                .chain(retained.borrow().rx.iter())
                .all(|b| *b == 0)
        );
        assert_eq!(t.receive(&mut [0; 32]), Err(Error::Closed));
    }
    #[test]
    fn cancellation_before_first_poll_keeps_stream_drop_single_owned() {
        struct Device(Rc<Cell<usize>>);
        impl NetworkDevice for Device {
            fn address(&self) -> [u8; 6] {
                [2, 0, 0, 0, 0, 1]
            }
            fn receive(
                &mut self,
                _: &mut [u8],
            ) -> Result<Option<usize>, gen_hal::services::DeviceError> {
                Ok(None)
            }
            fn transmit(&mut self, _: &[u8]) -> Result<(), gen_hal::services::DeviceError> {
                Ok(())
            }
        }
        impl Drop for Device {
            fn drop(&mut self) {
                self.0.set(self.0.get() + 1);
            }
        }
        let drops = Rc::new(Cell::new(0));
        let connection = Connection::new(
            Device(drops.clone()),
            crate::Configuration {
                address: [10, 0, 2, 15],
                prefix: 24,
                gateway: [10, 0, 2, 2],
                server: [10, 0, 2, 2],
                port: 443,
                local_port: 50_000,
            },
            || 1,
            11,
        )
        .unwrap();
        let shared = SharedIo::new(connection);
        let reader = shared.clone();
        let writer = shared.clone();
        drop(reader);
        assert_eq!(drops.get(), 0);
        drop(writer);
        assert_eq!(drops.get(), 0);
        drop(shared);
        assert_eq!(drops.get(), 1);
    }
    #[test]
    fn auth_denial_status_survives_the_peer_disappearing_before_our_close_reply() {
        let wire = Rc::new(RefCell::new(Wire::default()));
        let mut task = open_task(wire.clone());
        wire.borrow_mut().write_failed = true;
        feed(&wire, &server_frame(8, true, &4003u16.to_be_bytes()));
        assert_eq!(task.poll(), Some(Ok(Close { code: Some(4003) })));
        assert_eq!(task.next_deadline_ms(), Ok(None));
    }
    #[test]
    fn endpoint_is_exact_and_fixed_transport_storage_is_accounted() {
        assert!(core::mem::size_of::<Flow>() <= 35 * 1024);
        std::println!(
            "WSS_STORAGE flow={} codec={} wire={} tls_records={}",
            core::mem::size_of::<Flow>(),
            core::mem::size_of::<Codec>(),
            2 * wire::WIRE_BYTES,
            2 * 18_432
        );
        let bearer = "a".repeat(64);
        for (host, origin, token) in [
            ("cloud.ogen.test\r\nX:bad", ORIGIN, bearer.as_str()),
            ("cloud.ogen.test", "http://ogen.os", bearer.as_str()),
            ("cloud.ogen.test", ORIGIN, "short"),
        ] {
            assert!(matches!(
                OwnedEndpoint::new(Endpoint {
                    host,
                    port: 443,
                    origin,
                    root: b"CA",
                    utc: 1_800_000_000,
                    bearer: token
                }),
                Err(Error::Configuration)
            ));
        }
    }
    #[test]
    fn graceful_close_keeps_pong_and_receives_the_peer_ack_without_a_second_close() {
        let wire = Rc::new(RefCell::new(Wire::default()));
        let mut task = open_task(wire.clone());
        task.close(1000).unwrap();
        for _ in 0..3 {
            assert_eq!(task.poll(), None);
        }
        assert_eq!(task.next_deadline_ms(), Ok(Some(5_009)));
        feed(&wire, &server_frame(9, true, b"during-close"));
        for _ in 0..3 {
            assert_eq!(task.poll(), None);
        }
        let sent = wire.borrow().outgoing.clone();
        let mut peer = embedded_websocket::WebSocketServer::new_server();
        peer.state = embedded_websocket::WebSocketState::Open;
        let mut bytes = [0; 128];
        let closed = peer.read(&sent, &mut bytes).unwrap();
        assert_eq!(
            closed.message_type,
            embedded_websocket::WebSocketReceiveMessageType::CloseMustReply
        );
        peer.state = embedded_websocket::WebSocketState::Open;
        let pong = peer.read(&sent[closed.len_from..], &mut bytes).unwrap();
        assert_eq!(
            pong.message_type,
            embedded_websocket::WebSocketReceiveMessageType::Pong
        );
        assert_eq!(&bytes[..pong.len_to], b"during-close");
        feed(&wire, &server_frame(8, true, &1000u16.to_be_bytes()));
        assert_eq!(task.poll(), Some(Ok(Close { code: Some(1000) })));
        assert_eq!(wire.borrow().outgoing, sent);
    }
}
