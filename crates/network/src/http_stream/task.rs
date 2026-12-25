//! Service-owned asynchronous HTTP job with bounded upload/download mailboxes.
//! Construct and poll in the service context, outside UI and hard resident
//! deadlines. Poll never allocates a body-sized buffer; the existing TLS
//! handshake still allocates bounded certificate/record storage. Every borrow
//! ends before returning Pending. This is not a hard realtime TLS executor.
use super::{CHUNK_BYTES, Head, Method, Request, Scratch, Sink, TlsRequest};
use crate::{Connection, Error};
use alloc::{boxed::Box, rc::Rc, vec::Vec};
use core::{
    cell::RefCell,
    future::{Future, poll_fn},
    pin::Pin,
    task::{Context, Poll, Waker},
};
use embedded_io_async::{ErrorType, Read};
use gen_hal::services::NetworkDevice;
use zeroize::{Zeroize, Zeroizing};
const QUEUE: usize = 2;
struct Chunk {
    bytes: [u8; CHUNK_BYTES],
    len: usize,
    offset: usize,
}
impl Chunk {
    const fn empty() -> Self {
        Self {
            bytes: [0; CHUNK_BYTES],
            len: 0,
            offset: 0,
        }
    }
}
struct Mailbox {
    chunks: [Chunk; QUEUE],
    first: usize,
    len: usize,
}
impl Mailbox {
    const fn new() -> Self {
        Self {
            chunks: [const { Chunk::empty() }; QUEUE],
            first: 0,
            len: 0,
        }
    }
    fn push(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if bytes.is_empty() || bytes.len() > CHUNK_BYTES {
            return Err(Error::Configuration);
        }
        if self.len == QUEUE {
            return Err(Error::Capacity);
        }
        let slot = &mut self.chunks[(self.first + self.len) % QUEUE];
        slot.bytes[..bytes.len()].copy_from_slice(bytes);
        slot.len = bytes.len();
        slot.offset = 0;
        self.len += 1;
        Ok(())
    }
    fn pop(&mut self, out: &mut [u8]) -> Option<usize> {
        if self.len == 0 {
            return None;
        }
        let slot = &mut self.chunks[self.first];
        let n = out.len().min(slot.len - slot.offset);
        out[..n].copy_from_slice(&slot.bytes[slot.offset..slot.offset + n]);
        slot.bytes[slot.offset..slot.offset + n].zeroize();
        slot.offset += n;
        if slot.offset == slot.len {
            slot.len = 0;
            slot.offset = 0;
            self.first = (self.first + 1) % QUEUE;
            self.len -= 1;
        }
        Some(n)
    }
    fn clear(&mut self) {
        for c in &mut self.chunks {
            c.bytes.zeroize();
            c.len = 0;
            c.offset = 0;
        }
        self.first = 0;
        self.len = 0;
    }
}
struct Flow {
    upload: Mailbox,
    download: Mailbox,
    head: Option<Head>,
    expected: u64,
    provided: u64,
    consumed: u64,
    cancelled: bool,
}
impl Drop for Flow {
    fn drop(&mut self) {
        self.upload.clear();
        self.download.clear();
    }
}
struct Upload(Rc<RefCell<Flow>>);
struct Download(Rc<RefCell<Flow>>);
impl ErrorType for Upload {
    type Error = Error;
}
impl Read for Upload {
    async fn read(&mut self, out: &mut [u8]) -> Result<usize, Error> {
        if out.is_empty() {
            return Ok(0);
        }
        poll_fn(|_| {
            let Ok(mut f) = self.0.try_borrow_mut() else {
                return Poll::Pending;
            };
            if f.cancelled {
                return Poll::Ready(Err(Error::Closed));
            }
            if let Some(n) = f.upload.pop(out) {
                f.consumed += n as u64;
                Poll::Ready(Ok(n))
            } else if f.consumed == f.expected {
                Poll::Ready(Ok(0))
            } else {
                Poll::Pending
            }
        })
        .await
    }
}
impl Sink for Download {
    async fn begin(&mut self, head: &Head) -> Result<(), Error> {
        let mut f = self.0.try_borrow_mut().map_err(|_| Error::Device)?;
        if f.cancelled {
            return Err(Error::Closed);
        }
        f.head = Some(*head);
        Ok(())
    }
    async fn append(&mut self, bytes: &[u8]) -> Result<(), Error> {
        poll_fn(|_| {
            let Ok(mut f) = self.0.try_borrow_mut() else {
                return Poll::Pending;
            };
            if f.cancelled {
                return Poll::Ready(Err(Error::Closed));
            }
            if f.download.len == QUEUE {
                return Poll::Pending;
            }
            Poll::Ready(f.download.push(bytes))
        })
        .await
    }
}
struct OwnedContext {
    origin: [u8; 268],
    origin_len: usize,
    application: [u8; 128],
    application_len: usize,
}
impl OwnedContext {
    fn new(context: crate::http::BrowserContext<'_>) -> Self {
        let mut value = Self {
            origin: [0; 268],
            origin_len: context.origin.len(),
            application: [0; 128],
            application_len: context.application.len(),
        };
        value.origin[..value.origin_len].copy_from_slice(context.origin.as_bytes());
        value.application[..value.application_len].copy_from_slice(context.application.as_bytes());
        value
    }
    fn borrowed(&self) -> crate::http::BrowserContext<'_> {
        crate::http::BrowserContext {
            origin: core::str::from_utf8(&self.origin[..self.origin_len]).unwrap_or(""),
            application: core::str::from_utf8(&self.application[..self.application_len])
                .unwrap_or(""),
        }
    }
}
struct OwnedRequest {
    method: Method,
    host: [u8; 253],
    host_len: usize,
    port: Option<u16>,
    admin_protocol: Option<super::AdminProtocol>,
    bearer: [u8; 128],
    bearer_len: usize,
    path: [u8; 512],
    path_len: usize,
    content: [u8; 95],
    content_len: usize,
    body: u64,
    max: u64,
    context: Option<OwnedContext>,
}
impl OwnedRequest {
    fn new(
        r: Request<'_>,
        context: Option<crate::http::BrowserContext<'_>>,
    ) -> Result<Self, Error> {
        let mut validation = Zeroizing::new([0u8; 1024]);
        match context {
            Some(context) => super::encode_application_request(&r, context, &mut *validation)?,
            None => super::encode_request(&r, &mut *validation)?,
        };
        let mut out = Self {
            method: r.method,
            host: [0; 253],
            host_len: r.host.len(),
            port: r.port,
            admin_protocol: r.admin_protocol,
            bearer: [0; 128],
            bearer_len: r.bearer.map_or(0, str::len),
            path: [0; 512],
            path_len: r.path.len(),
            content: [0; 95],
            content_len: r.content_type.len(),
            body: r.body_bytes,
            max: r.max_response_bytes,
            context: context.map(OwnedContext::new),
        };
        out.host[..out.host_len].copy_from_slice(r.host.as_bytes());
        if let Some(bearer) = r.bearer {
            out.bearer[..out.bearer_len].copy_from_slice(bearer.as_bytes());
        }
        out.path[..out.path_len].copy_from_slice(r.path.as_bytes());
        out.content[..out.content_len].copy_from_slice(r.content_type.as_bytes());
        Ok(out)
    }
    fn borrowed(&self) -> Request<'_> {
        Request {
            method: self.method,
            port: self.port,
            admin_protocol: self.admin_protocol,
            bearer: (self.bearer_len != 0)
                .then(|| core::str::from_utf8(&self.bearer[..self.bearer_len]).unwrap_or("")),
            host: core::str::from_utf8(&self.host[..self.host_len]).unwrap_or(""),
            path: core::str::from_utf8(&self.path[..self.path_len]).unwrap_or(""),
            content_type: core::str::from_utf8(&self.content[..self.content_len]).unwrap_or(""),
            body_bytes: self.body,
            max_response_bytes: self.max,
        }
    }
}
impl Drop for OwnedRequest {
    fn drop(&mut self) {
        self.host.zeroize();
        self.path.zeroize();
        self.content.zeroize();
        self.bearer.zeroize();
    }
}

/// Single-context task, not Send. Poll on input/queue-space or the shared network
/// deadline; no executor or periodic busy polling is hidden here. Heads and body
/// bytes are provisional until `result()` is successful AND the sink commits.
type ExchangeFuture = Pin<Box<dyn Future<Output = Result<Head, Error>>>>;
pub struct Task {
    future: Option<ExchangeFuture>,
    flow: Rc<RefCell<Flow>>,
    result: Option<Result<Head, Error>>,
}
impl Task {
    #[cfg(test)]
    pub(crate) fn json_fixture(
        expected: u64,
        head: Head,
        response: Vec<u8>,
        sent: Rc<RefCell<Vec<u8>>>,
    ) -> Self {
        let flow = Self::flow(expected);
        let io = flow.clone();
        let future = Box::pin(async move {
            let mut upload = Upload(io.clone());
            let mut chunk = Zeroizing::new([0; CHUNK_BYTES]);
            let mut remaining = expected;
            while remaining != 0 {
                let length = upload.read(&mut *chunk).await?;
                if length == 0 {
                    return Err(Error::Closed);
                }
                sent.borrow_mut().extend_from_slice(&chunk[..length]);
                chunk[..length].zeroize();
                remaining -= length as u64;
            }
            let mut download = Download(io);
            download.begin(&head).await?;
            for chunk in response.chunks(CHUNK_BYTES) {
                download.append(chunk).await?;
            }
            Ok(head)
        });
        Self {
            future: Some(future),
            flow,
            result: None,
        }
    }
    fn flow(expected: u64) -> Rc<RefCell<Flow>> {
        Rc::new(RefCell::new(Flow {
            upload: Mailbox::new(),
            download: Mailbox::new(),
            head: None,
            expected,
            provided: 0,
            consumed: 0,
            cancelled: false,
        }))
    }
    /// Plain HTTP is only for an explicitly admitted carrier profile. No secure
    /// mode falls back here after a TLS error.
    pub fn plain<D: NetworkDevice + 'static>(
        mut connection: Connection<D>,
        request: Request<'_>,
    ) -> Result<Self, Error> {
        if request.bearer.is_some() {
            return Err(Error::Configuration);
        }
        let owned = OwnedRequest::new(request, None)?;
        let flow = Self::flow(owned.body);
        let io = flow.clone();
        let future = Box::pin(async move {
            connection.connected().await?;
            let mut upload = Upload(io.clone());
            let mut download = Download(io);
            let mut scratch = Scratch::new();
            super::exchange(
                &mut connection,
                owned.borrowed(),
                &mut upload,
                &mut download,
                &mut scratch,
            )
            .await
        });
        Ok(Self {
            future: Some(future),
            flow,
            result: None,
        })
    }
    pub fn tls<D: NetworkDevice + 'static>(
        connection: Connection<D>,
        request: Request<'_>,
        root: &[u8],
        epoch: u64,
        seed: &mut [u8; 32],
    ) -> Result<Self, Error> {
        Self::tls_context(connection, request, None, root, epoch, seed)
    }
    /// Application headers are copied and validated before any connection I/O.
    pub fn tls_application<D: NetworkDevice + 'static>(
        connection: Connection<D>,
        request: Request<'_>,
        context: crate::http::BrowserContext<'_>,
        root: &[u8],
        epoch: u64,
        seed: &mut [u8; 32],
    ) -> Result<Self, Error> {
        Self::tls_context(connection, request, Some(context), root, epoch, seed)
    }
    fn tls_context<D: NetworkDevice + 'static>(
        connection: Connection<D>,
        request: Request<'_>,
        context: Option<crate::http::BrowserContext<'_>>,
        root: &[u8],
        epoch: u64,
        seed: &mut [u8; 32],
    ) -> Result<Self, Error> {
        if root.is_empty() || root.len() > 8192 {
            seed.zeroize();
            return Err(Error::Configuration);
        }
        let owned = match OwnedRequest::new(request, context) {
            Ok(v) => v,
            Err(e) => {
                seed.zeroize();
                return Err(e);
            }
        };
        let root: Vec<u8> = root.into();
        let mut secret = Zeroizing::new(*seed);
        seed.zeroize();
        let flow = Self::flow(owned.body);
        let io = flow.clone();
        let future = Box::pin(async move {
            let mut upload = Upload(io.clone());
            let mut download = Download(io);
            let mut scratch = Scratch::new();
            super::exchange_tls_context(
                connection,
                TlsRequest {
                    root: &root,
                    epoch,
                    http: owned.borrowed(),
                },
                owned.context.as_ref().map(OwnedContext::borrowed),
                &mut secret,
                &mut upload,
                &mut download,
                &mut scratch,
            )
            .await
        });
        Ok(Self {
            future: Some(future),
            flow,
            result: None,
        })
    }
    /// Capacity means mailbox backpressure. It never partially accepts a chunk.
    pub fn provide_body(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let mut f = self.flow.try_borrow_mut().map_err(|_| Error::Device)?;
        if self.result.is_some() || f.cancelled {
            return Err(Error::Closed);
        }
        if bytes.len() as u64 > f.expected - f.provided {
            return Err(Error::Capacity);
        }
        f.upload.push(bytes)?;
        f.provided += bytes.len() as u64;
        Ok(())
    }
    pub fn poll(&mut self) -> Option<Result<Head, Error>> {
        if let Some(future) = &mut self.future
            && let Poll::Ready(result) = future
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
        {
            self.future = None;
            self.result = Some(result);
            if result.is_err() {
                self.clear_private();
            }
        }
        self.result
    }
    pub fn result(&self) -> Option<Result<Head, Error>> {
        self.result
    }
    pub fn head(&self) -> Option<Head> {
        self.flow.try_borrow().ok()?.head
    }
    /// None means await more input; Some(0) is a fully framed completed body.
    pub fn read_response(&mut self, out: &mut [u8]) -> Result<Option<usize>, Error> {
        let mut f = self.flow.try_borrow_mut().map_err(|_| Error::Device)?;
        if let Some(Err(e)) = self.result {
            return Err(e);
        }
        if f.cancelled {
            return Err(Error::Closed);
        }
        if out.is_empty() {
            return Ok(Some(0));
        }
        if let Some(n) = f.download.pop(out) {
            return Ok(Some(n));
        }
        Ok(self.result.map(|_| 0))
    }
    fn clear_private(&mut self) {
        if let Ok(mut f) = self.flow.try_borrow_mut() {
            f.cancelled = true;
            f.upload.clear();
            f.download.clear();
            f.head = None;
        }
    }
    pub fn cancel(&mut self) {
        self.future = None;
        self.result = Some(Err(Error::Closed));
        self.clear_private();
    }
}
impl Drop for Task {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn task(expected: u64) -> Task {
        Task {
            future: None,
            flow: Task::flow(expected),
            result: None,
        }
    }
    #[test]
    fn upload_has_atomic_backpressure_and_consumed_storage_is_erased() {
        let mut t = task(3 * CHUNK_BYTES as u64);
        let chunk = [0xa7; CHUNK_BYTES];
        t.provide_body(&chunk).unwrap();
        t.provide_body(&chunk).unwrap();
        assert_eq!(t.provide_body(&chunk), Err(Error::Capacity));
        assert_eq!(t.flow.borrow().provided, 2 * CHUNK_BYTES as u64);
        let mut reader = Upload(t.flow.clone());
        let mut out = [0; CHUNK_BYTES];
        let mut read = core::pin::pin!(reader.read(&mut out));
        assert_eq!(
            read.as_mut().poll(&mut Context::from_waker(Waker::noop())),
            Poll::Ready(Ok(CHUNK_BYTES))
        );
        assert!(
            t.flow.borrow().upload.chunks[0]
                .bytes
                .iter()
                .all(|b| *b == 0)
        );
        t.provide_body(&chunk).unwrap();
        assert_eq!(t.flow.borrow().provided, 3 * CHUNK_BYTES as u64);
        assert_eq!(t.provide_body(b"x"), Err(Error::Capacity));
    }
    #[test]
    fn response_backpressure_resumes_without_duplicate_chunks() {
        let mut t = task(0);
        let mut sink = Download(t.flow.clone());
        let mut append = core::pin::pin!(async {
            sink.append(b"first").await?;
            sink.append(b"second").await?;
            sink.append(b"third").await
        });
        let mut cx = Context::from_waker(Waker::noop());
        assert!(append.as_mut().poll(&mut cx).is_pending());
        let mut out = [0; 16];
        assert_eq!(t.read_response(&mut out), Ok(Some(5)));
        assert_eq!(&out[..5], b"first");
        assert_eq!(append.as_mut().poll(&mut cx), Poll::Ready(Ok(())));
        assert_eq!(t.read_response(&mut out), Ok(Some(6)));
        assert_eq!(&out[..6], b"second");
        assert_eq!(t.read_response(&mut out), Ok(Some(5)));
        assert_eq!(&out[..5], b"third");
        assert_eq!(t.read_response(&mut out), Ok(None));
    }
    #[test]
    fn cancellation_erases_both_mailboxes_and_prevents_late_publication() {
        let mut t = task(6);
        t.provide_body(b"secret").unwrap();
        t.flow.borrow_mut().download.push(b"private").unwrap();
        let retained = t.flow.clone();
        t.cancel();
        assert_eq!(t.poll(), Some(Err(Error::Closed)));
        assert_eq!(t.provide_body(b"x"), Err(Error::Closed));
        assert_eq!(t.read_response(&mut [0; 8]), Err(Error::Closed));
        for q in [&retained.borrow().upload, &retained.borrow().download] {
            assert_eq!(q.len, 0);
            assert!(q.chunks.iter().all(|c| c.bytes.iter().all(|b| *b == 0)));
        }
        let mut sink = Download(retained);
        let mut write = core::pin::pin!(sink.append(b"late"));
        assert_eq!(
            write.as_mut().poll(&mut Context::from_waker(Waker::noop())),
            Poll::Ready(Err(Error::Closed))
        );
    }
}
