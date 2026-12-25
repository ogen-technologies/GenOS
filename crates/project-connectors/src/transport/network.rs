//! gen-network adapter: owns exactly one already-admitted stream. The pinned
//! futures retain TLS records across Pending and release only that stream.
use super::{Error, POLL_BYTES, Port, Result};
use alloc::{boxed::Box, rc::Rc, string::String, vec, vec::Vec};
use core::{
    cell::RefCell,
    future::{Future, poll_fn},
    pin::Pin,
    task::{Context, Poll, Waker},
};
use embedded_io_async::{ErrorType, Read, Write};
use gen_hal::services::NetworkDevice;
use gen_network::{Connection, Provider, TlsConfig, TlsConnection, TlsContext};
use zeroize::{Zeroize, Zeroizing};

pub struct TlsEndpoint<'a> {
    pub host: &'a str,
    pub port: u16,
    pub root: &'a [u8],
    pub utc: u64,
}
pub struct PlainEndpoint<'a> {
    pub host: &'a str,
    pub port: u16,
    pub allow_cleartext: bool,
}
struct Flow {
    opened: bool,
    rx: Zeroizing<Vec<u8>>,
    tx: Zeroizing<Vec<u8>>,
    tx_pending: bool,
    tx_ack: bool,
    repoll: bool,
}
impl Flow {
    fn new() -> Self {
        Self {
            opened: false,
            rx: Zeroizing::new(Vec::with_capacity(POLL_BYTES)),
            tx: Zeroizing::new(Vec::with_capacity(POLL_BYTES)),
            tx_pending: false,
            tx_ack: false,
            repoll: false,
        }
    }
    fn clear(&mut self) {
        self.opened = false;
        self.rx.zeroize();
        self.tx.zeroize();
        self.tx_pending = false;
        self.tx_ack = false;
    }
}
type Shared = Rc<RefCell<Flow>>;
type Job = Pin<Box<dyn Future<Output = Result<()>>>>;
pub struct NetworkPort {
    job: Option<Job>,
    flow: Shared,
    error: Option<Error>,
    encrypted: bool,
    host: String,
    port: u16,
    deadline: Box<dyn Fn() -> Option<u64>>,
}
impl NetworkPort {
    pub fn plain<D: NetworkDevice + 'static>(
        connection: Connection<D>,
        endpoint: PlainEndpoint<'_>,
    ) -> Result<Self> {
        if !endpoint.allow_cleartext || !valid_host(endpoint.host) || endpoint.port == 0 {
            return Err(Error::Denied);
        }
        let network = connection.network();
        let deadline = Box::new(move || network.next_deadline_ms().ok().flatten());
        let flow = Rc::new(RefCell::new(Flow::new()));
        let owned = flow.clone();
        let job = Box::pin(async move {
            let mut connection = connection;
            connection.connected().await.map_err(map)?;
            owned.try_borrow_mut().map_err(|_| Error::Transport)?.opened = true;
            let mut read = SharedIo::new(connection);
            let mut write = read.clone();
            pumps(&mut read, &mut write, &owned).await
        });
        Ok(Self {
            job: Some(job),
            flow,
            error: None,
            encrypted: false,
            host: endpoint.host.into(),
            port: endpoint.port,
            deadline,
        })
    }
    pub fn tls<D: NetworkDevice + 'static>(
        connection: Connection<D>,
        endpoint: TlsEndpoint<'_>,
        seed: &mut [u8; 32],
    ) -> Result<Self> {
        if !valid_host(endpoint.host)
            || endpoint.port == 0
            || endpoint.root.is_empty()
            || endpoint.root.len() > 8192
            || endpoint.utc < 1_700_000_000
        {
            seed.zeroize();
            return Err(Error::Invalid);
        }
        let host = String::from(endpoint.host);
        let sni = host.clone();
        let root = endpoint.root.to_vec();
        let utc = endpoint.utc;
        let mut entropy = Zeroizing::new(*seed);
        seed.zeroize();
        let network = connection.network();
        let deadline = Box::new(move || network.next_deadline_ms().ok().flatten());
        let flow = Rc::new(RefCell::new(Flow::new()));
        let owned = flow.clone();
        let job = Box::pin(async move {
            let mut connection = connection;
            connection.connected().await.map_err(map)?;
            let mut provider = Provider::new(&root, utc, &mut entropy).map_err(map)?;
            let mut incoming = Zeroizing::new(vec![0; 18432]);
            let mut outgoing = Zeroizing::new(vec![0; 18432]);
            let settings = TlsConfig::new().with_server_name(&sni);
            let mut tls =
                TlsConnection::new(SharedIo::new(connection), &mut incoming, &mut outgoing);
            tls.open(TlsContext::new(&settings, &mut provider))
                .await
                .map_err(|_| Error::Transport)?;
            owned.try_borrow_mut().map_err(|_| Error::Transport)?.opened = true;
            let (mut read, mut write) = tls.split();
            pumps(&mut read, &mut write, &owned).await
        });
        Ok(Self {
            job: Some(job),
            flow,
            error: None,
            encrypted: true,
            host,
            port: endpoint.port,
            deadline,
        })
    }
    fn pump(&mut self) {
        if let Ok(mut f) = self.flow.try_borrow_mut() {
            f.repoll = false;
        }
        if let Some(job) = &mut self.job
            && let Poll::Ready(result) = job.as_mut().poll(&mut Context::from_waker(Waker::noop()))
        {
            self.job = None;
            self.error = Some(result.err().unwrap_or(Error::Closed));
        }
    }
    pub fn needs_poll(&self) -> bool {
        self.flow.try_borrow().is_ok_and(|f| f.repoll)
    }
    pub fn next_network_deadline_ms(&self) -> Option<u64> {
        (self.deadline)()
    }
}
impl Port for NetworkPort {
    fn poll_open(&mut self) -> Poll<Result<()>> {
        self.pump();
        let opened = self.flow.try_borrow().is_ok_and(|f| f.opened);
        if let Some(e) = self.error {
            if opened && e == Error::Closed {
                Poll::Ready(Ok(()))
            } else {
                Poll::Ready(Err(e))
            }
        } else if opened {
            Poll::Ready(Ok(()))
        } else {
            Poll::Pending
        }
    }
    fn poll_read(&mut self, out: &mut [u8]) -> Poll<Result<usize>> {
        self.pump();
        let Ok(mut f) = self.flow.try_borrow_mut() else {
            return Poll::Ready(Err(Error::Transport));
        };
        if !f.rx.is_empty() {
            let n = out.len().min(f.rx.len());
            out[..n].copy_from_slice(&f.rx[..n]);
            super::buffer::consume(&mut f.rx, n);
            f.repoll = true;
            return Poll::Ready(Ok(n));
        }
        if let Some(e) = self.error {
            if e == Error::Closed {
                Poll::Ready(Ok(0))
            } else {
                Poll::Ready(Err(e))
            }
        } else {
            Poll::Pending
        }
    }
    fn poll_write(&mut self, bytes: &[u8]) -> Poll<Result<usize>> {
        self.pump();
        if let Some(e) = self.error {
            return Poll::Ready(Err(e));
        }
        if bytes.is_empty() || bytes.len() > POLL_BYTES {
            return Poll::Ready(Err(Error::Invalid));
        }
        let Ok(mut f) = self.flow.try_borrow_mut() else {
            return Poll::Ready(Err(Error::Transport));
        };
        if f.tx_ack {
            if f.tx.as_slice() != bytes {
                return Poll::Ready(Err(Error::Protocol));
            }
            let n = f.tx.len();
            f.tx.zeroize();
            f.tx_ack = false;
            return Poll::Ready(Ok(n));
        }
        if !f.tx_pending {
            f.tx.extend_from_slice(bytes);
            f.tx_pending = true;
            f.repoll = true;
        } else if f.tx.as_slice() != bytes {
            return Poll::Ready(Err(Error::Protocol));
        }
        Poll::Pending
    }
    fn close(&mut self) {
        self.job = None;
        self.error = Some(Error::Closed);
        if let Ok(mut f) = self.flow.try_borrow_mut() {
            f.clear();
        }
    }
    fn encrypted(&self) -> bool {
        self.encrypted
    }
    fn binding(&self) -> (&str, u16) {
        (&self.host, self.port)
    }
    fn next_deadline_ms(&self) -> Option<u64> {
        self.next_network_deadline_ms()
    }
    fn needs_poll(&self) -> bool {
        NetworkPort::needs_poll(self)
    }
}
impl Drop for NetworkPort {
    fn drop(&mut self) {
        self.close();
    }
}
async fn pumps<R: Read, W: Write>(read: &mut R, write: &mut W, flow: &Shared) -> Result<()> {
    let mut receive = core::pin::pin!(receive(read, flow));
    let mut send = core::pin::pin!(send(write, flow));
    poll_fn(|cx| {
        if let Poll::Ready(result) = receive.as_mut().poll(cx) {
            return Poll::Ready(result);
        }
        send.as_mut().poll(cx)
    })
    .await
}
async fn pause(flow: &Shared) {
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
async fn receive<R: Read>(io: &mut R, flow: &Shared) -> Result<()> {
    let mut scratch = Zeroizing::new([0; POLL_BYTES]);
    loop {
        poll_fn(|_| match flow.try_borrow() {
            Ok(f) if f.rx.is_empty() => Poll::Ready(()),
            _ => Poll::Pending,
        })
        .await;
        let n = io
            .read(scratch.as_mut())
            .await
            .map_err(|_| Error::Transport)?;
        if n == 0 {
            return Err(Error::Closed);
        }
        if n > POLL_BYTES {
            return Err(Error::Protocol);
        }
        flow.try_borrow_mut()
            .map_err(|_| Error::Transport)?
            .rx
            .extend_from_slice(&scratch[..n]);
        scratch.zeroize();
        pause(flow).await;
    }
}
async fn send<W: Write>(io: &mut W, flow: &Shared) -> Result<()> {
    loop {
        poll_fn(|_| match flow.try_borrow() {
            Ok(f) if f.tx_pending && !f.tx_ack => Poll::Ready(()),
            _ => Poll::Pending,
        })
        .await;
        let bytes = Zeroizing::new(flow.try_borrow().map_err(|_| Error::Transport)?.tx.to_vec());
        io.write_all(&bytes).await.map_err(|_| Error::Transport)?;
        io.flush().await.map_err(|_| Error::Transport)?;
        {
            let mut f = flow.try_borrow_mut().map_err(|_| Error::Transport)?;
            f.tx_pending = false;
            f.tx_ack = true;
        }
        pause(flow).await;
    }
}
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
    type Error = gen_network::Error;
}
impl<D: NetworkDevice> Read for SharedIo<D> {
    async fn read(&mut self, out: &mut [u8]) -> core::result::Result<usize, Self::Error> {
        poll_fn(|cx| {
            let Ok(mut io) = self.0.try_borrow_mut() else {
                return Poll::Pending;
            };
            let mut future = core::pin::pin!(io.read(out));
            future.as_mut().poll(cx)
        })
        .await
    }
}
impl<D: NetworkDevice> Write for SharedIo<D> {
    async fn write(&mut self, bytes: &[u8]) -> core::result::Result<usize, Self::Error> {
        poll_fn(|cx| {
            let Ok(mut io) = self.0.try_borrow_mut() else {
                return Poll::Pending;
            };
            let mut future = core::pin::pin!(io.write(bytes));
            future.as_mut().poll(cx)
        })
        .await
    }
    async fn flush(&mut self) -> core::result::Result<(), Self::Error> {
        poll_fn(|cx| {
            let Ok(mut io) = self.0.try_borrow_mut() else {
                return Poll::Pending;
            };
            let mut future = core::pin::pin!(io.flush());
            future.as_mut().poll(cx)
        })
        .await
    }
}
fn map(error: gen_network::Error) -> Error {
    match error {
        gen_network::Error::Configuration => Error::Denied,
        gen_network::Error::Capacity => Error::Capacity,
        gen_network::Error::Timeout => Error::Timeout,
        gen_network::Error::Closed => Error::Closed,
        _ => Error::Transport,
    }
}
fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}
