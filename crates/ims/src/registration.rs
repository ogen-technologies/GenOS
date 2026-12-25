//! Authenticated REGISTER ownership tied to the actual UICC proof and staged
//! IMS access SAs. SIP bytes/transport and card APDUs remain injected. A parsed
//! 200 without rspauth, a matching Contact and the exact transaction never
//! publishes registration. This is not an IMS bearer or media admission.
use crate::{
    Error,
    dialog::{Text, address, split_routes},
    digest::Authorization,
    security::{Access, AccessSet},
    sip::{Encoder, Message, Method, Transport},
    transaction::{Action, ClientTransaction, Key},
};
use core::fmt::Write;
use zeroize::Zeroize;
const ROUTES: usize = 8;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    None,
    Retransmit,
    Registered { expires_ms: u64 },
    Deregistered,
    Rejected(u16),
    OutcomeUnknown,
    RefreshRequired,
    Expired,
}
struct Attempt {
    transaction: ClientTransaction,
    authorization: Authorization,
    contact: Text<256>,
    requested: u32,
}
/// One registration attempt may overlap one valid binding. Failures preserve
/// the binding only until its original expiry; no timer renews it implicitly.
pub struct Owner {
    generation: u64,
    now: u64,
    access: AccessSet,
    attempt: Option<Attempt>,
    expires: Option<u64>,
    refresh: Option<u64>,
    refresh_reported: bool,
    routes: [Text<256>; ROUTES],
    route_len: usize,
}
impl Owner {
    pub fn new(generation: u64, now: u64) -> Result<Self, Error> {
        Ok(Self {
            generation,
            now,
            access: AccessSet::new(generation, now)?,
            attempt: None,
            expires: None,
            refresh: None,
            refresh_reported: false,
            routes: core::array::from_fn(|_| Text::empty()),
            route_len: 0,
        })
    }
    pub fn access(&mut self) -> &mut AccessSet {
        &mut self.access
    }
    pub fn service_routes(&self) -> impl Iterator<Item = &str> {
        self.routes[..self.route_len].iter().map(Text::as_str)
    }
    pub fn expires_at(&self) -> Option<u64> {
        self.expires
    }
    pub fn deadline(&self) -> Option<u64> {
        self.access
            .deadline()
            .into_iter()
            .chain(self.expires)
            .chain(self.refresh.filter(|_| !self.refresh_reported))
            .chain(self.attempt.as_ref().and_then(|a| a.transaction.deadline()))
            .min()
    }
    fn check(&mut self, generation: u64, now: u64) -> Result<(), Error> {
        if generation != self.generation || generation == 0 {
            return Err(Error::Stale);
        }
        if now < self.now {
            self.revoke();
            return Err(Error::ClockRollback);
        }
        self.now = now;
        self.access.poll(generation, now)
    }
    /// Handover immediately after the already encoded REGISTER is accepted by
    /// transport. `access` must be the SAs that protected those exact bytes.
    /// Retransmit events must reuse those bytes, never rebuild a POST/MESSAGE.
    #[allow(clippy::too_many_arguments)]
    pub fn sent(
        &mut self,
        generation: u64,
        now: u64,
        access: Access,
        authorization: Authorization,
        key: Key,
        contact: &str,
        requested_seconds: u32,
        transport: Transport,
    ) -> Result<(), Error> {
        self.check(generation, now)?;
        if self.attempt.is_some() {
            return Err(Error::Capacity);
        }
        if key.method != Method::Register
            || authorization.method() != Method::Register
            || authorization.is_resynchronization()
        {
            return Err(Error::Authentication);
        }
        let contact = Text::new(address(contact)?)?;
        let transaction = ClientTransaction::sent(key, generation, transport, now)?;
        let ticket = self.access.stage(access, now)?;
        if ticket != authorization.ticket() {
            self.access.cancel_pending();
            return Err(Error::Stale);
        }
        self.attempt = Some(Attempt {
            transaction,
            authorization,
            contact,
            requested: requested_seconds,
        });
        Ok(())
    }
    pub fn response(
        &mut self,
        generation: u64,
        now: u64,
        message: &Message<'_>,
    ) -> Result<Event, Error> {
        self.check(generation, now)?;
        let action = self
            .attempt
            .as_mut()
            .ok_or(Error::Missing)?
            .transaction
            .response(message, generation, now)?;
        match action {
            Action::Provisional { .. } | Action::None => Ok(Event::None),
            Action::Final { status: 200..=299 } => {
                let attempt = self.attempt.take().ok_or(Error::Missing)?;
                let outcome = self.accept(attempt, message, generation, now);
                if outcome.is_err() {
                    self.access.cancel_pending();
                }
                outcome
            }
            Action::Final { status } => {
                self.attempt = None;
                self.access.cancel_pending();
                Ok(Event::Rejected(status))
            }
            Action::OutcomeUnknown => {
                self.attempt = None;
                self.access.cancel_pending();
                Ok(Event::OutcomeUnknown)
            }
            _ => Err(Error::Unsupported),
        }
    }
    fn accept(
        &mut self,
        attempt: Attempt,
        message: &Message<'_>,
        generation: u64,
        now: u64,
    ) -> Result<Event, Error> {
        let expires = contact_expiry(message, attempt.contact.as_str(), attempt.requested)?;
        let expires_ms = now
            .checked_add(u64::from(expires) * 1000)
            .ok_or(Error::Exhausted)?;
        let mut routes = core::array::from_fn(|_| Text::<256>::empty());
        let mut count = 0;
        for header in message
            .headers()
            .filter(|h| h.name.eq_ignore_ascii_case("Service-Route"))
        {
            for value in split_routes(header.value)? {
                if count == ROUTES {
                    return Err(Error::Capacity);
                }
                routes[count] = Text::new(address(value)?)?;
                count += 1;
            }
        }
        let info = message
            .header("Authentication-Info")?
            .ok_or(Error::Authentication)?;
        let proof = attempt
            .authorization
            .verify(generation, now, info, message.body)?;
        self.access.activate(proof, now, 32_000)?;
        if expires == 0 {
            self.clear_binding();
            return Ok(Event::Deregistered);
        }
        let expires_ms = expires_ms.min(self.access.active_expiry().ok_or(Error::Expired)?);
        self.expires = Some(expires_ms);
        let duration = expires_ms - now;
        self.refresh = Some(now + duration - duration / 5);
        self.refresh_reported = false;
        self.routes = routes;
        self.route_len = count;
        Ok(Event::Registered { expires_ms })
    }
    pub fn poll(&mut self, generation: u64, now: u64) -> Result<Event, Error> {
        self.check(generation, now)?;
        if self.expires.is_some_and(|end| now >= end)
            || self.expires.is_some() && self.access.active_ticket().is_none()
        {
            self.clear_binding();
            return Ok(Event::Expired);
        }
        if let Some(a) = &mut self.attempt {
            match a.transaction.poll(generation, now)? {
                Action::Retransmit => return Ok(Event::Retransmit),
                Action::OutcomeUnknown | Action::Terminated => {
                    self.attempt = None;
                    self.access.cancel_pending();
                    return Ok(Event::OutcomeUnknown);
                }
                _ => {}
            }
        }
        if !self.refresh_reported && self.refresh.is_some_and(|at| now >= at) {
            self.refresh_reported = true;
            return Ok(Event::RefreshRequired);
        }
        Ok(Event::None)
    }
    fn clear_binding(&mut self) {
        self.expires = None;
        self.refresh = None;
        self.refresh_reported = false;
        self.routes = core::array::from_fn(|_| Text::empty());
        self.route_len = 0;
    }
    pub fn cancel_attempt(&mut self) {
        self.attempt = None;
        self.access.cancel_pending();
    }
    pub fn revoke(&mut self) {
        self.cancel_attempt();
        self.access.revoke();
        self.clear_binding();
        self.generation = 0;
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        self.revoke();
    }
}
fn contact_expiry(message: &Message<'_>, contact: &str, requested: u32) -> Result<u32, Error> {
    let default = message
        .header("Expires")?
        .map(crate::sip::decimal)
        .transpose()?;
    let mut found = None;
    for field in message
        .headers()
        .filter(|h| h.name.eq_ignore_ascii_case("Contact") || h.name.eq_ignore_ascii_case("m"))
    {
        for value in split_routes(field.value)? {
            if address(value)? != contact {
                continue;
            }
            if found.is_some() {
                return Err(Error::Duplicate);
            }
            let end = value.rfind('>').ok_or(Error::Syntax)?;
            let mut expires = None;
            for p in value[end + 1..].split(';').skip(1) {
                if let Some((name, value)) = p.trim().split_once('=')
                    && name.eq_ignore_ascii_case("expires")
                    && expires.replace(crate::sip::decimal(value)?).is_some()
                {
                    return Err(Error::Duplicate);
                }
            }
            found = Some(expires.or(default).ok_or(Error::Missing)?);
        }
    }
    if requested == 0 {
        return if found.is_none_or(|v| v == 0) {
            Ok(0)
        } else {
            Err(Error::Authentication)
        };
    }
    Ok(found.ok_or(Error::Missing)?.min(requested))
}
/// Wire fields are supplied by the trusted profile/entropy owner. URI/contact
/// and identity are never inferred from user-visible labels or DNS alone.
pub struct Request<'a> {
    pub registrar: &'a str,
    pub via: &'a str,
    pub from: &'a str,
    pub to: &'a str,
    pub call_id: &'a str,
    pub cseq: u32,
    pub contact: &'a str,
    pub expires_seconds: u32,
}
pub fn encode(
    request: &Request<'_>,
    authorization: &Authorization,
    access: &Access,
    out: &mut [u8],
) -> Result<usize, Error> {
    let result = (|| {
        if !authorization.matches_request(Method::Register, request.registrar, b"") {
            return Err(Error::Authentication);
        }
        if request.cseq >= 1 << 31 {
            return Err(Error::Syntax);
        }
        address(request.contact)?;
        address(request.from)?;
        address(request.to)?;
        let mut e = Encoder::request(out, Method::Register, request.registrar)?;
        e.header("Via", request.via)?;
        e.header("Max-Forwards", "70")?;
        e.header("From", request.from)?;
        e.header("To", request.to)?;
        e.header("Call-ID", request.call_id)?;
        let mut cseq = Text::<32>::empty();
        write!(cseq, "{} REGISTER", request.cseq).map_err(|_| Error::Capacity)?;
        e.header("CSeq", cseq.as_str())?;
        e.header("Contact", request.contact)?;
        let mut expires = Text::<16>::empty();
        write!(expires, "{}", request.expires_seconds).map_err(|_| Error::Capacity)?;
        e.header("Expires", expires.as_str())?;
        e.header("Authorization", authorization.header())?;
        access.protected_headers(&mut e)?;
        e.finish(b"")
    })();
    if result.is_err() {
        out.zeroize();
    }
    result
}
