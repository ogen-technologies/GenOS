//! Bounded RFC 3261 dialog identity, route-set and in-dialog sequencing.
//! The transport/transaction owner must authenticate and correlate packets
//! before admission. Constructing a dialog does not admit media or a bearer.
//! No parser, socket or crypto is hidden inside UI, and no method allocates.
use crate::{
    Error,
    sip::{Encoder, Message, Method, StartLine},
    transaction::Key,
};
use core::fmt::Write;
use zeroize::Zeroize;
pub const MAX_ROUTES: usize = 8;
const URI_BYTES: usize = 256;
const NAME_BYTES: usize = 512;

pub(crate) struct Text<const N: usize> {
    bytes: [u8; N],
    len: usize,
}
impl<const N: usize> Text<N> {
    pub(crate) const fn empty() -> Self {
        Self {
            bytes: [0; N],
            len: 0,
        }
    }
    pub(crate) fn new(value: &str) -> Result<Self, Error> {
        if value.is_empty() || value.len() > N {
            return Err(Error::Capacity);
        }
        if value.bytes().any(|b| !(32..=126).contains(&b)) {
            return Err(Error::Syntax);
        }
        let mut out = Self::empty();
        out.bytes[..value.len()].copy_from_slice(value.as_bytes());
        out.len = value.len();
        Ok(out)
    }
    pub(crate) fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
}
impl<const N: usize> Drop for Text<N> {
    fn drop(&mut self) {
        self.bytes.zeroize();
        self.len = 0;
    }
}
impl<const N: usize> Write for Text<N> {
    fn write_str(&mut self, value: &str) -> core::fmt::Result {
        let end = self.len.checked_add(value.len()).ok_or(core::fmt::Error)?;
        self.bytes
            .get_mut(self.len..end)
            .ok_or(core::fmt::Error)?
            .copy_from_slice(value.as_bytes());
        self.len = end;
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Side {
    Client,
    Server,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    AwaitingAck,
    Confirmed,
    Terminating,
    Terminated,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Incoming {
    New(Method),
    Duplicate,
    Ack,
    RemoteBye,
}
/// A packet is borrowed only during validation; retained route/identity fields
/// are fixed-capacity and erased on teardown. Eight route URIs is a hard limit.
pub struct Dialog {
    generation: u64,
    call_id: Text<128>,
    local: Text<NAME_BYTES>,
    remote: Text<NAME_BYTES>,
    local_tag: Text<128>,
    remote_tag: Text<128>,
    target: Text<URI_BYTES>,
    local_contact: Text<URI_BYTES>,
    routes: [Text<URI_BYTES>; MAX_ROUTES],
    route_len: usize,
    local_cseq: u32,
    remote_cseq: Option<(u32, Method)>,
    local_invite: Option<u32>,
    remote_invite: Option<u32>,
    remote_ack_pending: bool,
    target_refresh: Option<(u32, Method)>,
    state: State,
    now: u64,
}
impl Dialog {
    /// A separately correlated 2xx creates one dialog per remote tag. The
    /// caller retains each fork and ACKs every 2xx using its own instance.
    pub fn from_success(
        generation: u64,
        now: u64,
        invite: &Message<'_>,
        success: &Message<'_>,
        key: &Key,
    ) -> Result<Self, Error> {
        if generation == 0 || key.method != Method::Invite {
            return Err(Error::Stale);
        }
        if !matches!(
            invite.start,
            StartLine::Request {
                method: Method::Invite,
                ..
            }
        ) || invite.cseq()? != (key.cseq, Method::Invite)
            || !key.matches(invite)?
            || !key.matches(success)?
        {
            return Err(Error::Stale);
        }
        if !matches!(
            success.start,
            StartLine::Response {
                status: 200..=299,
                ..
            }
        ) {
            return Err(Error::Syntax);
        }
        let local = required(invite, "From")?;
        if required(success, "From")? != local {
            return Err(Error::Stale);
        }
        let remote = required(success, "To")?;
        if address(required(invite, "To")?)? != address(remote)? {
            return Err(Error::Stale);
        }
        let mut out = Self::base(
            generation,
            now,
            Side::Client,
            required(invite, "Call-ID")?,
            local,
            remote,
            contact(success)?,
            contact(invite)?,
            key.cseq,
        )?;
        out.read_routes(success, true)?;
        out.state = State::Confirmed;
        Ok(out)
    }
    /// Called only when the UAS accepts an initial INVITE. Retransmissions must
    /// reuse this dialog/local tag and the server transaction's cached response.
    /// The 2xx response and its retransmission/ACK timer belong to that owner.
    pub fn accept_invite(
        generation: u64,
        now: u64,
        invite: &Message<'_>,
        local_tag: &str,
        local_contact: &str,
        initial_local_cseq: u32,
    ) -> Result<Self, Error> {
        if generation == 0
            || !matches!(
                invite.start,
                StartLine::Request {
                    method: Method::Invite,
                    ..
                }
            )
        {
            return Err(Error::Stale);
        }
        validate_tag(local_tag)?;
        let to = required(invite, "To")?;
        if tag(to)?.is_some() {
            return Err(Error::Stale);
        }
        let mut local = Text::<NAME_BYTES>::new(to)?;
        write!(local, ";tag={local_tag}").map_err(|_| Error::Capacity)?;
        let (cseq, method) = invite.cseq()?;
        let mut out = Self::base(
            generation,
            now,
            Side::Server,
            required(invite, "Call-ID")?,
            local.as_str(),
            required(invite, "From")?,
            contact(invite)?,
            address(local_contact)?,
            initial_local_cseq,
        )?;
        out.remote_invite = Some(cseq);
        out.remote_cseq = Some((cseq, method));
        out.read_routes(invite, false)?;
        Ok(out)
    }
    #[allow(clippy::too_many_arguments)]
    fn base(
        generation: u64,
        now: u64,
        side: Side,
        call_id: &str,
        local: &str,
        remote: &str,
        target: &str,
        local_contact: &str,
        cseq: u32,
    ) -> Result<Self, Error> {
        if cseq >= (1 << 31) {
            return Err(Error::Syntax);
        }
        Ok(Self {
            generation,
            now,
            call_id: Text::new(call_id)?,
            local: Text::new(local)?,
            remote: Text::new(remote)?,
            local_tag: Text::new(tag(local)?.ok_or(Error::Missing)?)?,
            remote_tag: Text::new(tag(remote)?.ok_or(Error::Missing)?)?,
            target: Text::new(target)?,
            local_contact: Text::new(local_contact)?,
            routes: core::array::from_fn(|_| Text::empty()),
            route_len: 0,
            local_cseq: cseq,
            remote_cseq: None,
            local_invite: (side == Side::Client).then_some(cseq),
            remote_invite: None,
            remote_ack_pending: side == Side::Server,
            target_refresh: None,
            state: State::AwaitingAck,
        })
    }
    fn read_routes(&mut self, message: &Message<'_>, reverse: bool) -> Result<(), Error> {
        for field in message
            .headers()
            .filter(|h| h.name.eq_ignore_ascii_case("Record-Route"))
        {
            for value in split_routes(field.value)? {
                if self.route_len == MAX_ROUTES {
                    return Err(Error::Capacity);
                }
                self.routes[self.route_len] = Text::new(address(value)?)?;
                self.route_len += 1;
            }
        }
        if reverse {
            self.routes[..self.route_len].reverse();
        }
        Ok(())
    }
    pub const fn state(&self) -> State {
        self.state
    }
    pub fn remote_target(&self) -> &str {
        self.target.as_str()
    }
    pub fn route_set(&self) -> impl Iterator<Item = &str> {
        self.routes[..self.route_len].iter().map(Text::as_str)
    }
    pub fn local_identity(&self) -> &str {
        self.local.as_str()
    }
    fn check(&mut self, generation: u64, now: u64) -> Result<(), Error> {
        if generation != self.generation || self.generation == 0 {
            return Err(Error::Stale);
        }
        if now < self.now {
            self.revoke();
            return Err(Error::ClockRollback);
        }
        self.now = now;
        if self.state == State::Terminated {
            return Err(Error::Stale);
        }
        Ok(())
    }
    fn matches_incoming(&self, message: &Message<'_>) -> Result<bool, Error> {
        Ok(required(message, "Call-ID")? == self.call_id.as_str()
            && tag(required(message, "To")?)? == Some(self.local_tag.as_str())
            && tag(required(message, "From")?)? == Some(self.remote_tag.as_str()))
    }
    /// Duplicate/stale requests produce no application action. A BYE becomes
    /// terminated only after the transaction owner queues its response.
    pub fn incoming(
        &mut self,
        generation: u64,
        now: u64,
        message: &Message<'_>,
    ) -> Result<Incoming, Error> {
        self.check(generation, now)?;
        let StartLine::Request { method, .. } = message.start else {
            return Err(Error::Syntax);
        };
        if !self.matches_incoming(message)? {
            return Err(Error::Stale);
        }
        let (cseq, _) = message.cseq()?;
        if method == Method::Ack {
            if self.remote_invite != Some(cseq) {
                return Err(Error::Stale);
            }
            if self.remote_ack_pending {
                self.remote_ack_pending = false;
                if self.state == State::AwaitingAck {
                    self.state = State::Confirmed;
                }
                return Ok(Incoming::Ack);
            }
            return Ok(Incoming::Duplicate);
        }
        if !matches!(
            method,
            Method::Bye
                | Method::Invite
                | Method::Update
                | Method::Info
                | Method::Message
                | Method::Options
                | Method::Notify
                | Method::Refer
        ) {
            return Err(Error::Unsupported);
        }
        if let Some((previous, previous_method)) = self.remote_cseq {
            if cseq < previous || cseq == previous && method != previous_method {
                return Err(Error::Stale);
            }
            if cseq == previous {
                return Ok(Incoming::Duplicate);
            }
        }
        if self.state == State::Terminating {
            return Err(Error::Stale);
        }
        self.remote_cseq = Some((cseq, method));
        if method == Method::Bye {
            self.state = State::Terminating;
            Ok(Incoming::RemoteBye)
        } else {
            Ok(Incoming::New(method))
        }
    }
    /// Encode a fresh in-dialog request. The result's exact bytes must be held
    /// by ClientTransaction for retransmission; calling again is a NEW CSeq.
    /// ACK to the initial 2xx retains the INVITE CSeq and never advances it.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &mut self,
        generation: u64,
        now: u64,
        method: Method,
        via: &str,
        content_type: Option<&str>,
        body: &[u8],
        out: &mut [u8],
    ) -> Result<usize, Error> {
        let result = self.encode_inner(generation, now, method, via, content_type, body, out);
        if result.is_err() {
            out.zeroize();
        }
        result
    }
    #[allow(clippy::too_many_arguments)]
    fn encode_inner(
        &mut self,
        generation: u64,
        now: u64,
        method: Method,
        via: &str,
        content_type: Option<&str>,
        body: &[u8],
        out: &mut [u8],
    ) -> Result<usize, Error> {
        self.check(generation, now)?;
        if !matches!(
            method,
            Method::Ack
                | Method::Bye
                | Method::Invite
                | Method::Update
                | Method::Info
                | Method::Message
                | Method::Options
                | Method::Notify
                | Method::Refer
        ) {
            return Err(Error::Unsupported);
        }
        if matches!(method, Method::Invite | Method::Update) && self.target_refresh.is_some() {
            return Err(Error::Capacity);
        }
        if self.state != State::Confirmed && method != Method::Ack {
            return Err(Error::Stale);
        }
        let cseq = if method == Method::Ack {
            self.local_invite.ok_or(Error::Stale)?
        } else {
            self.local_cseq
                .checked_add(1)
                .filter(|v| *v < (1 << 31))
                .ok_or(Error::Exhausted)?
        };
        let strict = self.route_len > 0 && !loose(self.routes[0].as_str());
        let target = if strict {
            self.routes[0].as_str()
        } else {
            self.target.as_str()
        };
        let mut encoder = Encoder::request(out, method, target)?;
        encoder.header("Via", via)?;
        encoder.header("Max-Forwards", "70")?;
        encoder.header("From", self.local.as_str())?;
        encoder.header("To", self.remote.as_str())?;
        encoder.header("Call-ID", self.call_id.as_str())?;
        let mut sequence = Text::<48>::empty();
        write!(sequence, "{cseq} {}", method.as_str()).map_err(|_| Error::Capacity)?;
        encoder.header("CSeq", sequence.as_str())?;
        for route in &self.routes[usize::from(strict)..self.route_len] {
            route_header(&mut encoder, route.as_str())?;
        }
        if strict {
            route_header(&mut encoder, self.target.as_str())?;
        }
        if matches!(method, Method::Invite | Method::Update) {
            let mut contact = Text::<258>::empty();
            write!(contact, "<{}>", self.local_contact.as_str()).map_err(|_| Error::Capacity)?;
            encoder.header("Contact", contact.as_str())?;
        }
        if let Some(value) = content_type {
            encoder.header("Content-Type", value)?;
        } else if !body.is_empty() {
            return Err(Error::Missing);
        }
        let len = encoder.finish(body)?;
        if method != Method::Ack {
            self.local_cseq = cseq;
        }
        if matches!(method, Method::Invite | Method::Update) {
            self.target_refresh = Some((cseq, method));
            if method == Method::Invite {
                self.local_invite = None;
            }
        }
        // Terminating prevents a second independent BYE or another call edit.
        if method == Method::Bye {
            self.state = State::Terminating;
        }
        Ok(len)
    }
    /// Apply a target refresh only after its transaction has accepted the
    /// matching 2xx. Routes never change during an established dialog.
    pub fn refresh_target(
        &mut self,
        generation: u64,
        now: u64,
        response: &Message<'_>,
        key: &Key,
    ) -> Result<(), Error> {
        self.check(generation, now)?;
        if self.target_refresh != Some((key.cseq, key.method))
            || !key.matches(response)?
            || !matches!(
                response.start,
                StartLine::Response {
                    status: 200..=299,
                    ..
                }
            )
            || required(response, "Call-ID")? != self.call_id.as_str()
            || tag(required(response, "From")?)? != Some(self.local_tag.as_str())
            || tag(required(response, "To")?)? != Some(self.remote_tag.as_str())
        {
            return Err(Error::Stale);
        }
        let target = Text::new(contact(response)?)?;
        self.target = target;
        self.target_refresh = None;
        if key.method == Method::Invite {
            self.local_invite = Some(key.cseq);
        }
        Ok(())
    }
    /// Commit an inbound target refresh only after its accepted 2xx is queued.
    /// The SDP offer/answer owner is responsible for glare and codec admission.
    pub fn accept_remote_refresh(
        &mut self,
        generation: u64,
        now: u64,
        request: &Message<'_>,
    ) -> Result<(), Error> {
        self.check(generation, now)?;
        let (cseq, method) = request.cseq()?;
        if !matches!(
            request.start,
            StartLine::Request {
                method: Method::Invite | Method::Update,
                ..
            }
        ) || self.remote_cseq != Some((cseq, method))
            || !self.matches_incoming(request)?
        {
            return Err(Error::Stale);
        }
        let target = Text::new(contact(request)?)?;
        self.target = target;
        if method == Method::Invite {
            self.remote_invite = Some(cseq);
            self.remote_ack_pending = true;
        }
        Ok(())
    }
    /// A rejected or failed local re-INVITE/UPDATE leaves the remote target
    /// unchanged. Transport uncertainty is resolved by its transaction owner.
    pub fn cancel_refresh(&mut self) {
        self.target_refresh = None;
    }
    pub fn terminate(&mut self) {
        self.revoke();
    }
    fn revoke(&mut self) {
        self.state = State::Terminated;
        self.generation = 0;
        self.call_id = Text::empty();
        self.local = Text::empty();
        self.remote = Text::empty();
        self.local_tag = Text::empty();
        self.remote_tag = Text::empty();
        self.target = Text::empty();
        self.local_contact = Text::empty();
        self.target_refresh = None;
        self.local_invite = None;
        self.remote_invite = None;
        self.remote_ack_pending = false;
        self.routes = core::array::from_fn(|_| Text::empty());
        self.route_len = 0;
    }
}
fn required<'a>(message: &Message<'a>, name: &str) -> Result<&'a str, Error> {
    message.header(name)?.ok_or(Error::Missing)
}
fn validate_tag(value: &str) -> Result<(), Error> {
    if value.is_empty() || value.len() > 128 || !value.bytes().all(crate::sip::token) {
        Err(Error::Syntax)
    } else {
        Ok(())
    }
}
fn tag(value: &str) -> Result<Option<&str>, Error> {
    let end = value.rfind('>').ok_or(Error::Unsupported)?;
    address(value)?;
    let mut result = None;
    let tail = value[end + 1..].trim();
    if !tail.is_empty() && !tail.starts_with(';') {
        return Err(Error::Syntax);
    }
    for p in tail.split(';').skip(1) {
        let Some((name, value)) = p.trim().split_once('=') else {
            continue;
        };
        if name.eq_ignore_ascii_case("tag") {
            validate_tag(value)?;
            if result.replace(value).is_some() {
                return Err(Error::Duplicate);
            }
        }
    }
    Ok(result)
}
pub(crate) fn address(value: &str) -> Result<&str, Error> {
    let start = value.find('<').ok_or(Error::Unsupported)?;
    let end = value[start + 1..]
        .find('>')
        .map(|v| start + 1 + v)
        .ok_or(Error::Syntax)?;
    let uri = &value[start + 1..end];
    if !(uri.starts_with("sip:") || uri.starts_with("sips:"))
        || uri.len() > URI_BYTES
        || uri.len() < 5
        || uri
            .bytes()
            .any(|b| b <= 32 || b >= 127 || matches!(b, b'<' | b'>' | b'"' | b','))
        || value[end + 1..].contains(['<', '>'])
    {
        return Err(Error::Syntax);
    }
    Ok(uri)
}
fn contact<'a>(message: &Message<'a>) -> Result<&'a str, Error> {
    let value = required(message, "Contact")?;
    if split_routes(value)?.count() != 1 {
        return Err(Error::Unsupported);
    }
    address(value)
}
fn loose(uri: &str) -> bool {
    uri.split('?')
        .next()
        .unwrap_or(uri)
        .split(';')
        .skip(1)
        .any(|p| {
            p.split('=')
                .next()
                .is_some_and(|v| v.eq_ignore_ascii_case("lr"))
        })
}
fn route_header(encoder: &mut Encoder<'_>, uri: &str) -> Result<(), Error> {
    let mut value = Text::<258>::empty();
    write!(value, "<{uri}>").map_err(|_| Error::Capacity)?;
    encoder.header("Route", value.as_str())
}
/// This profile permits quoted display names, but no comma inside one. The
/// unsupported form is rejected rather than splitting a route incorrectly.
pub(crate) fn split_routes(value: &str) -> Result<impl Iterator<Item = &str>, Error> {
    let mut quoted = false;
    let mut escaped = false;
    let mut depth = 0;
    for b in value.bytes() {
        if escaped {
            escaped = false;
            continue;
        }
        if quoted && b == b'\\' {
            escaped = true;
            continue;
        }
        if b == b'"' {
            quoted = !quoted;
            continue;
        }
        if quoted {
            if b == b',' {
                return Err(Error::Unsupported);
            }
            continue;
        }
        match b {
            b'<' if depth == 0 => depth = 1,
            b'>' if depth == 1 => depth = 0,
            b'<' | b'>' => return Err(Error::Syntax),
            b',' if depth != 0 => return Err(Error::Unsupported),
            _ => {}
        }
    }
    if quoted || escaped || depth != 0 {
        return Err(Error::Syntax);
    }
    Ok(value.split(',').map(str::trim))
}
