//! ES9+ transport on the shared resident TCP owner; TLS/JSON/storage execute
//! in Background. No redirect, POST retry, proxy, or plaintext alternative.
use super::{
    download::{Remote, Ticket},
    es9,
};
use crate::{
    Error,
    carrier::{HttpUrl, RouteChoice},
    mms::network::Trust,
    private_io::{Blob, BlobId, CHUNK_BYTES, Store},
};
use gen_hal::services::NetworkDevice;
use gen_network::{
    Connection,
    http_stream::{self, Task},
};
/// Trusted routing composition. Open only the explicit route on its existing
/// SharedNetwork authority; reject stale selection instead of using a default.
pub trait Routes {
    type Device: NetworkDevice + 'static;
    fn connect(
        &mut self,
        route: RouteChoice<'_>,
        url: &HttpUrl,
        deadline: u64,
    ) -> Result<Connection<Self::Device>, Error>;
    fn trust(&mut self, host: &str, seed: &mut [u8; 32]) -> Result<Trust<'_>, Error>;
}
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

pub struct Https<R: Routes> {
    routes: R,
    task: Option<Task>,
    ticket: Option<Ticket>,
    body: Option<Blob>,
    sent: u32,
    staging: Option<BlobId>,
    length: u32,
    received: u32,
    hash: Sha256,
    head: bool,
}
impl<R: Routes> Https<R> {
    pub fn new(routes: R) -> Self {
        Self {
            routes,
            task: None,
            ticket: None,
            body: None,
            sent: 0,
            staging: None,
            length: 0,
            received: 0,
            hash: Sha256::new(),
            head: false,
        }
    }
}
fn convert(error: gen_network::Error) -> Error {
    match error {
        gen_network::Error::Configuration | gen_network::Error::Protocol => Error::Invalid,
        gen_network::Error::Device => Error::Unavailable,
        gen_network::Error::Capacity => Error::Bounds,
        gen_network::Error::Timeout => Error::Timeout,
        gen_network::Error::Tls => Error::Forbidden,
        gen_network::Error::Closed => Error::OutcomeUnknown,
    }
}
impl<R: Routes> Remote for Https<R> {
    fn begin(
        &mut self,
        ticket: Ticket,
        route: RouteChoice<'_>,
        host: &str,
        path: &str,
        body: &Blob,
        deadline: u64,
    ) -> Result<(), Error> {
        if self.task.is_some() {
            return Err(Error::Busy);
        }
        route.key()?;
        if !matches!(
            path,
            es9::INITIATE | es9::AUTHENTICATE | es9::PACKAGE | es9::NOTIFY | es9::CANCEL
        ) {
            return Err(Error::Unsupported);
        }
        let mut raw = [0; 512];
        let n = 8 + host.len() + path.len();
        if n > raw.len() {
            return Err(Error::Bounds);
        }
        raw[..8].copy_from_slice(b"https://");
        raw[8..8 + host.len()].copy_from_slice(host.as_bytes());
        raw[8 + host.len()..n].copy_from_slice(path.as_bytes());
        let url = HttpUrl::new(core::str::from_utf8(&raw[..n]).map_err(|_| Error::Invalid)?)?;
        if url.host() != host || url.port() != 443 {
            return Err(Error::Invalid);
        }
        let connection = self.routes.connect(route, &url, deadline)?;
        let mut seed = Zeroizing::new([0; 32]);
        let trust = self.routes.trust(host, &mut seed)?;
        let request = http_stream::Request {
            method: http_stream::Method::Post,
            host,
            port: None,
            path,
            content_type: "application/json",
            admin_protocol: Some(http_stream::AdminProtocol::GsmaRspV2_2_2),
            bearer: None,
            body_bytes: u64::from(body.length),
            max_response_bytes: es9::MAX_JSON as u64,
        };
        let task = Task::tls(
            connection,
            request,
            trust.root,
            trust.utc_seconds,
            &mut seed,
        )
        .map_err(convert)?;
        self.task = Some(task);
        self.ticket = Some(ticket);
        self.body = Some(body.clone());
        self.sent = 0;
        self.staging = None;
        self.length = 0;
        self.received = 0;
        self.hash = Sha256::new();
        self.head = false;
        Ok(())
    }
    fn poll<S: Store>(&mut self, store: &mut S, ticket: Ticket) -> Result<Option<Blob>, Error> {
        if self.ticket != Some(ticket) {
            return Err(Error::Stale);
        }
        let mut bytes = Zeroizing::new([0; CHUNK_BYTES]);
        let result = (|| {
            let task = self.task.as_mut().ok_or(Error::Stale)?;
            if let Some(Err(error)) = task.poll() {
                return Err(convert(error));
            }
            let body = self.body.as_ref().ok_or(Error::Invalid)?;
            if self.sent < body.length {
                let n = (body.length - self.sent).min(CHUNK_BYTES as u32) as usize;
                if store.read(body, self.sent, &mut bytes[..n])? != n {
                    return Err(Error::Bounds);
                }
                match task.provide_body(&bytes[..n]) {
                    Ok(()) => self.sent += n as u32,
                    Err(gen_network::Error::Capacity) => {}
                    Err(error) => return Err(convert(error)),
                }
                return Ok(None);
            }
            if !self.head {
                let Some(head) = task.head() else {
                    return Ok(None);
                };
                if head.status != 200
                    || !head
                        .content_type()
                        .split(';')
                        .next()
                        .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"))
                {
                    return Err(Error::Rejected);
                }
                self.length = u32::try_from(head.body_bytes).map_err(|_| Error::Bounds)?;
                if self.length == 0 || self.length as usize > es9::MAX_JSON {
                    return Err(Error::Bounds);
                }
                self.staging = Some(store.reserve(self.length)?);
                self.head = true;
                return Ok(None);
            }
            match task.read_response(&mut bytes[..]).map_err(convert)? {
                None => Ok(None),
                Some(0) => {
                    if self.received != self.length {
                        return Err(Error::Bounds);
                    }
                    let blob = store.seal(
                        self.staging.ok_or(Error::Invalid)?,
                        self.received,
                        self.hash.clone().finalize().into(),
                    )?;
                    self.staging = None;
                    self.task = None;
                    self.ticket = None;
                    self.body = None;
                    self.hash = Sha256::new();
                    Ok(Some(blob))
                }
                Some(n) => {
                    if n > bytes.len()
                        || self
                            .received
                            .checked_add(n as u32)
                            .is_none_or(|end| end > self.length)
                    {
                        return Err(Error::Bounds);
                    }
                    store.append(
                        self.staging.ok_or(Error::Invalid)?,
                        self.received,
                        &bytes[..n],
                    )?;
                    self.hash.update(&bytes[..n]);
                    self.received += n as u32;
                    Ok(None)
                }
            }
        })();
        if result.is_err() {
            self.cancel(ticket);
            if let Some(id) = self.staging.take() {
                let _ = store.discard(id);
            }
        }
        result
    }
    fn cancel(&mut self, ticket: Ticket) {
        if self.ticket == Some(ticket) {
            if let Some(task) = self.task.as_mut() {
                task.cancel();
            }
            self.task = None;
            self.ticket = None;
            self.body = None;
            self.hash = Sha256::new();
            self.sent.zeroize();
        }
    }
}
impl<R: Routes> Drop for Https<R> {
    fn drop(&mut self) {
        if let Some(ticket) = self.ticket {
            self.cancel(ticket);
        }
    }
}
