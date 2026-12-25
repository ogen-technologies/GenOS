//! MM1 adapter over the one resident HTTP/TLS task owner. The BSP selects an
//! observed PDP route; absent routes return Unavailable rather than falling back
//! to another SIM, Wi-Fi or an independent TCP/IP stack.
use super::{
    MIME, Method,
    stream::{self, StreamTicket},
};
use crate::{
    Error,
    carrier::{HttpUrl, Profile},
};
use gen_hal::services::NetworkDevice;
use gen_network::{
    Connection,
    http_stream::{self, Task},
};
use zeroize::Zeroizing;

pub struct Trust<'a> {
    pub root: &'a [u8],
    pub utc_seconds: u64,
}
/// Trusted service composition. connect must use Connection::on on the existing
/// SharedNetwork and the explicitly selected profile, not Connection::new.
pub trait Routes {
    type Device: NetworkDevice + 'static;
    fn connect(
        &mut self,
        profile: &Profile,
        url: &HttpUrl,
        deadline_micros: u64,
    ) -> Result<Connection<Self::Device>, Error>;
    /// Supply audited CA trust, current wall time and fresh platform entropy.
    /// This is never derived from message input or the graphics profile.
    fn trust(&mut self, host: &str, seed: &mut [u8; 32]) -> Result<Trust<'_>, Error>;
}
pub struct Http<R: Routes> {
    routes: R,
    task: Option<Task>,
    ticket: Option<StreamTicket>,
    sent: u32,
    head_sent: bool,
    ended: bool,
}
impl<R: Routes> Http<R> {
    pub fn new(routes: R) -> Self {
        Self {
            routes,
            task: None,
            ticket: None,
            sent: 0,
            head_sent: false,
            ended: false,
        }
    }
}
fn convert(error: gen_network::Error) -> Error {
    match error {
        gen_network::Error::Configuration => Error::Invalid,
        gen_network::Error::Device => Error::Unavailable,
        gen_network::Error::Timeout => Error::Timeout,
        gen_network::Error::Capacity => Error::Bounds,
        gen_network::Error::Tls => Error::Forbidden,
        gen_network::Error::Closed => Error::OutcomeUnknown,
        gen_network::Error::Protocol => Error::Invalid,
    }
}
impl<R: Routes> stream::Transport for Http<R> {
    fn begin(&mut self, ticket: StreamTicket, request: stream::Request<'_>) -> Result<(), Error> {
        if self.task.is_some() && !self.ended {
            return Err(Error::Busy);
        }
        if ticket.binding != request.profile.binding()
            || ticket.profile_revision != request.profile.revision()
        {
            return Err(Error::Stale);
        }
        if !request
            .profile
            .mms()
            .ok_or(Error::Unsupported)?
            .permits(request.url)
        {
            return Err(Error::Forbidden);
        }
        // The current shared HTTP request grammar has origin-form targets and
        // a DNS/IPv4 Host field. Explicitly refuse unrepresentable routes.
        if request.profile.mms().is_none_or(|m| m.proxy().is_some())
            || request.url.host().contains(':')
        {
            return Err(Error::Unsupported);
        }
        let raw = request.url.as_str();
        let skip = if request.url.tls() { 8 } else { 7 };
        let path_at = raw[skip..]
            .find(['/', '?'])
            .map(|n| n + skip)
            .unwrap_or(raw.len());
        let mut path = [0u8; 513];
        let tail = &raw.as_bytes()[path_at..];
        let len = if tail.first() == Some(&b'/') {
            path[..tail.len()].copy_from_slice(tail);
            tail.len()
        } else {
            path[0] = b'/';
            path[1..tail.len() + 1].copy_from_slice(tail);
            tail.len() + 1
        };
        let path = core::str::from_utf8(&path[..len]).map_err(|_| Error::Invalid)?;
        let http = http_stream::Request {
            method: match request.method {
                Method::Get => http_stream::Method::Get,
                Method::Post => http_stream::Method::Post,
            },
            host: request.url.host(),
            port: Some(request.url.port()),
            path,
            content_type: MIME,
            admin_protocol: None,
            bearer: None,
            body_bytes: u64::from(request.length),
            max_response_bytes: u64::from(request.maximum),
        };
        let connection = self
            .routes
            .connect(request.profile, request.url, request.deadline)?;
        let task = if request.url.tls() {
            let mut seed = Zeroizing::new([0; 32]);
            let trust = self.routes.trust(request.url.host(), &mut seed)?;
            Task::tls(connection, http, trust.root, trust.utc_seconds, &mut seed)
                .map_err(convert)?
        } else {
            Task::plain(connection, http).map_err(convert)?
        };
        self.task = Some(task);
        self.ticket = Some(ticket);
        self.sent = 0;
        self.head_sent = false;
        self.ended = false;
        Ok(())
    }
    fn write(&mut self, ticket: StreamTicket, offset: u32, bytes: &[u8]) -> Result<usize, Error> {
        if self.ticket != Some(ticket) || offset != self.sent {
            return Err(Error::Stale);
        }
        let task = self.task.as_mut().ok_or(Error::Stale)?;
        if let Some(Err(error)) = task.poll() {
            return Err(convert(error));
        }
        match task.provide_body(bytes) {
            Ok(()) => {
                self.sent = self
                    .sent
                    .checked_add(bytes.len() as u32)
                    .ok_or(Error::Bounds)?;
                Ok(bytes.len())
            }
            Err(gen_network::Error::Capacity) => Ok(0),
            Err(error) => Err(convert(error)),
        }
    }
    fn poll(&mut self, output: &mut [u8]) -> Result<Option<stream::Event>, Error> {
        if self.ended {
            return Ok(None);
        }
        if output.is_empty() {
            return Err(Error::Bounds);
        }
        let task = self.task.as_mut().ok_or(Error::Stale)?;
        let ticket = self.ticket.ok_or(Error::Stale)?;
        if let Some(Err(error)) = task.poll() {
            return Err(convert(error));
        }
        if !self.head_sent {
            let Some(head) = task.head() else {
                return Ok(None);
            };
            self.head_sent = true;
            return Ok(Some(stream::Event::Head {
                ticket,
                status: head.status,
                mms: head
                    .content_type()
                    .split(';')
                    .next()
                    .is_some_and(|m| m.trim().eq_ignore_ascii_case(MIME)),
                length: u32::try_from(head.body_bytes).map_err(|_| Error::Bounds)?,
            }));
        }
        match task.read_response(output).map_err(convert)? {
            None => Ok(None),
            Some(0) => {
                self.ended = true;
                Ok(Some(stream::Event::End { ticket }))
            }
            Some(length) => Ok(Some(stream::Event::Data { ticket, length })),
        }
    }
    fn cancel(&mut self, ticket: StreamTicket) {
        if self.ticket == Some(ticket) {
            if let Some(task) = self.task.as_mut() {
                task.cancel();
            }
            self.task = None;
            self.ticket = None;
            self.ended = true;
        }
    }
}
