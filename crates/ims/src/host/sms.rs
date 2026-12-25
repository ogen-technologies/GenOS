//! SMS-over-IMS actor (3GPP TS 24.341). SIP receipt is not RP acceptance.
//! Incoming messages are acknowledged at RP only after durable journal commit.
use super::{
    Profile,
    calls::{answer_simple, message_key, random, required, response, via},
    registration::Session,
};
use crate::{
    dialog::Text,
    sip::{Encoder, Message, Method, StartLine, Transport},
    sms::{self, Incoming},
    transaction::{Action, ClientTransaction, Key},
};
use core::fmt::Write;
use gen_hal::services::{EntropySource, NetworkDevice};
use gen_telephony::{
    Error,
    inbox::{OwnedTpdu, ReceiptToken, ReceivedReport, ReceivedSms, ReceivedWap},
    service::{Event, Ticket},
};
use zeroize::{Zeroize, Zeroizing};
const BYTES: usize = gen_network::resident::DATAGRAM_BYTES;
const RP_TIMEOUT: u64 = 64_000; // Greater than SIP Timer F (32 seconds).
/// Explicit carrier/UICC-supplied addressing. No guessed SMSC or IP-SM-GW.
pub struct Configuration {
    centre: sms::ServiceCentre,
    psi: Text<256>,
    gateway: Text<256>,
}
impl Configuration {
    pub fn new(smsc: &str, service_uri: &str, gateway_uri: &str) -> Result<Self, Error> {
        for value in [service_uri, gateway_uri] {
            uri(value)?;
        }
        Ok(Self {
            centre: sms::ServiceCentre::new(smsc).map_err(super::signal_error)?,
            psi: Text::new(service_uri).map_err(super::signal_error)?,
            gateway: Text::new(gateway_uri).map_err(super::signal_error)?,
        })
    }
}
fn uri(s: &str) -> Result<(), Error> {
    if !(s.starts_with("sip:") || s.starts_with("tel:"))
        || s.len() < 5
        || s.bytes()
            .any(|c| c <= 32 || c >= 127 || matches!(c, b'<' | b'>' | b'"' | b'\\' | b','))
    {
        return Err(Error::Invalid);
    }
    Ok(())
}
struct Wire {
    bytes: [u8; BYTES],
    len: usize,
}
impl Wire {
    fn new() -> Self {
        Self {
            bytes: [0; BYTES],
            len: 0,
        }
    }
    fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}
impl Drop for Wire {
    fn drop(&mut self) {
        self.bytes.zeroize();
        self.len = 0;
    }
}
struct Tx {
    wire: Wire,
    key: Key,
    client: ClientTransaction,
    done: bool,
}
impl Tx {
    fn poll<D: NetworkDevice>(
        &mut self,
        s: &mut Session<D>,
        epoch: u64,
        now: u64,
    ) -> Result<bool, Error> {
        if self.done {
            return Ok(true);
        }
        match self.client.poll(epoch, now).map_err(super::signal_error)? {
            Action::Retransmit => s.queue(self.wire.bytes(), false, now)?,
            Action::OutcomeUnknown => return Err(Error::OutcomeUnknown),
            _ => {}
        }
        Ok(false)
    }
    fn receive(&mut self, m: &Message<'_>, epoch: u64, now: u64) -> Result<bool, Error> {
        if !self.key.matches(m).map_err(super::signal_error)? {
            return Ok(false);
        }
        match self
            .client
            .response(m, epoch, now)
            .map_err(super::signal_error)?
        {
            Action::Final { status: 200..=299 } => self.done = true,
            Action::Final { .. } => return Err(Error::Rejected),
            Action::OutcomeUnknown => return Err(Error::OutcomeUnknown),
            _ => {}
        }
        Ok(true)
    }
}
struct Outgoing {
    ticket: Ticket,
    reference: u8,
    tp_reference: u8,
    tx: Tx,
    until: u64,
}
// Fixed, accounted storage avoids allocation in the receive owner.
#[allow(clippy::large_enum_variant)]
enum Receipt {
    Sms(ReceivedSms),
    Report(ReceivedReport),
    Wap(ReceivedWap),
}
struct Received {
    token: ReceiptToken,
    key: Key,
    call_id: Text<128>,
    reference: u8,
    response: Wire,
    receipt: Option<Receipt>,
    issued: bool,
    ack: Option<Tx>,
    commit: bool,
    reject: bool,
    is_wap: bool,
    until: u64,
}
pub(super) struct Owner {
    outgoing: Option<Outgoing>,
    accepted: [Option<(Key, u64)>; 8],
    incoming: [Option<Received>; 2],
    serial: u64,
    reference: u8,
    enabled: bool,
    wap: bool,
    events: [Option<Event>; 4],
    read: usize,
    count: usize,
    retry: u64,
}
impl Owner {
    pub(super) fn new() -> Self {
        Self {
            outgoing: None,
            accepted: core::array::from_fn(|_| None),
            incoming: [None, None],
            serial: 0,
            reference: 0,
            enabled: false,
            wap: false,
            events: [None; 4],
            read: 0,
            count: 0,
            retry: 0,
        }
    }
    pub(super) fn enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            for r in self.incoming.iter_mut().flatten() {
                if !r.commit {
                    r.receipt = None;
                    r.reject = true;
                }
            }
        }
    }
    pub(super) fn wap(&mut self, enabled: bool) {
        self.wap = enabled;
        if !enabled {
            for r in self.incoming.iter_mut().flatten() {
                if r.is_wap && !r.commit {
                    r.receipt = None;
                    r.reject = true;
                }
            }
        }
    }
    pub(super) fn can_receive(&self) -> bool {
        self.count < 4
    }
    pub(super) fn pop(&mut self) -> Option<Event> {
        if self.count == 0 {
            return None;
        }
        let v = self.events[self.read].take();
        self.read = (self.read + 1) % 4;
        self.count -= 1;
        v
    }
    fn event(&mut self, e: Event) {
        self.events[(self.read + self.count) % 4] = Some(e);
        self.count += 1;
    }
    pub(super) fn clear(&mut self) {
        self.outgoing = None;
        self.accepted = core::array::from_fn(|_| None);
        self.incoming = [None, None];
        self.events = [None; 4];
        self.count = 0;
        self.read = 0;
        self.retry = 0;
        self.enabled = false;
        self.wap = false;
    }
    pub(super) fn failed(&mut self) {
        let ticket = self.outgoing.as_ref().map(|o| o.ticket);
        self.clear();
        if let Some(ticket) = ticket {
            self.event(Event::Completed {
                ticket,
                result: Err(Error::OutcomeUnknown),
            });
        }
    }
    pub(super) fn deadline(&self) -> Option<u64> {
        self.outgoing
            .iter()
            .flat_map(|o| {
                Some(o.until)
                    .into_iter()
                    .chain((!o.tx.done).then(|| o.tx.client.deadline()).flatten())
            })
            .chain(self.incoming.iter().flatten().flat_map(|r| {
                (if r.ack.is_none() && (r.commit || r.reject) {
                    Some(0)
                } else {
                    Some(r.until)
                })
                .into_iter()
                .chain(
                    r.ack
                        .as_ref()
                        .filter(|a| !a.done)
                        .and_then(|a| a.client.deadline()),
                )
            }))
            .min()
            .map(|due| due.max(self.retry))
    }
    pub(super) fn send<D: NetworkDevice, E: EntropySource>(
        &mut self,
        ticket: Ticket,
        tpdu: &[u8],
        profile: &Profile,
        s: &mut Session<D>,
        entropy: &mut E,
        now: u64,
    ) -> Result<(), Error> {
        let config = profile.sms.as_ref().ok_or(Error::Unsupported)?;
        if self.outgoing.is_some() || self.count > 2 || s.queue_free() == 0 {
            return Err(Error::Busy);
        }
        if self
            .accepted
            .iter()
            .all(|v| v.as_ref().is_some_and(|(_, until)| now < *until))
        {
            return Err(Error::Busy);
        }
        if s.registered_until().is_none_or(|t| t <= now) {
            return Err(Error::NoService);
        }
        let tp_reference = *tpdu.get(1).ok_or(Error::Invalid)?;
        let reference = self.reference.wrapping_add(1);
        let mut rp = Zeroizing::new([0; sms::MAX_RPDU]);
        let body =
            sms::submit(reference, &config.centre, tpdu, &mut *rp).map_err(super::signal_error)?;
        let tx = request(
            profile,
            s,
            entropy,
            config.psi.as_str(),
            None,
            body,
            ticket.modem_epoch,
            now,
        )?;
        self.reference = reference;
        self.outgoing = Some(Outgoing {
            ticket,
            reference,
            tp_reference,
            tx,
            until: now.saturating_add(RP_TIMEOUT),
        });
        Ok(())
    }
    pub(super) fn poll<D: NetworkDevice, E: EntropySource>(
        &mut self,
        profile: &Profile,
        s: &mut Session<D>,
        entropy: &mut E,
        epoch: u64,
        now: u64,
    ) -> Result<(), Error> {
        for a in &mut self.accepted {
            if a.as_ref().is_some_and(|(_, until)| now >= *until) {
                *a = None;
            }
        }
        if s.queue_free() < 3 || self.count > 2 {
            self.retry = now.saturating_add(1);
            return Ok(());
        }
        self.retry = now;
        if let Some(o) = &mut self.outgoing {
            let result = if now >= o.until {
                Err(Error::OutcomeUnknown)
            } else {
                o.tx.poll(s, epoch, now).map(|_| ())
            };
            if let Err(error) = result {
                let ticket = o.ticket;
                self.outgoing = None;
                self.event(Event::Completed {
                    ticket,
                    result: Err(error),
                });
            }
        }
        for slot in &mut self.incoming {
            let Some(r) = slot else { continue };
            if r.ack.as_ref().is_some_and(|a| a.done) && now >= r.until {
                *slot = None;
                continue;
            }
            if r.ack.is_none() && (r.commit || r.reject || now >= r.until) {
                r.receipt = None;
                let mut body = [0u8; 4];
                let len = if r.commit {
                    body[..2].copy_from_slice(&sms::acknowledge(r.reference));
                    2
                } else {
                    body.copy_from_slice(
                        &sms::reject(r.reference, 41).map_err(super::signal_error)?,
                    );
                    4
                };
                let target = profile
                    .sms
                    .as_ref()
                    .ok_or(Error::Unsupported)?
                    .gateway
                    .as_str();
                r.ack = Some(request(
                    profile,
                    s,
                    entropy,
                    target,
                    Some(r.call_id.as_str()),
                    &body[..len],
                    epoch,
                    now,
                )?);
                r.until = now.saturating_add(RP_TIMEOUT);
            }
            if let Some(a) = &mut r.ack
                && a.poll(s, epoch, now).is_err()
            {
                *slot = None;
            }
        }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn receive<D: NetworkDevice>(
        &mut self,
        m: &Message<'_>,
        server: bool,
        profile: &Profile,
        subscription: gen_telephony::SubscriptionId,
        epoch: u64,
        s: &mut Session<D>,
        now: u64,
    ) -> Result<(), Error> {
        if matches!(m.start, StartLine::Response { .. }) {
            if let Some(o) = &mut self.outgoing
                && o.tx.key.matches(m).map_err(super::signal_error)?
            {
                if let Err(e) = o.tx.receive(m, epoch, now) {
                    let ticket = o.ticket;
                    self.outgoing = None;
                    self.event(Event::Completed {
                        ticket,
                        result: Err(e),
                    });
                }
                return Ok(());
            }
            for r in self.incoming.iter_mut().flatten() {
                if let Some(a) = &mut r.ack
                    && a.key.matches(m).map_err(super::signal_error)?
                {
                    if a.receive(m, epoch, now).is_err() {
                        a.done = true;
                    }
                    r.until = now.saturating_add(32_000);
                    return Ok(());
                }
            }
            return Ok(());
        }
        let valid = profile.sms.as_ref().is_some_and(|config| {
            let target = s
                .contact()
                .split('<')
                .nth(1)
                .and_then(|v| v.split('>').next());
            matches!(m.start,StartLine::Request{method:Method::Message,uri} if Some(uri)==target)
                && m.header("P-Asserted-Identity")
                    .ok()
                    .flatten()
                    .and_then(identity)
                    == Some(config.gateway.as_str())
                && m.header("Content-Type") == Ok(Some("application/vnd.3gpp.sms"))
                && matches!(
                    m.header("Content-Transfer-Encoding"),
                    Ok(None | Some("binary"))
                )
                && m.header("Require") == Ok(None)
        });
        if !valid || !server {
            return answer_simple(s, m, server, 488, "Not Acceptable Here", now);
        }
        let key = message_key(m)?;
        if self
            .accepted
            .iter()
            .flatten()
            .any(|(k, until)| now < *until && k.matches(m) == Ok(true))
        {
            return answer_simple(s, m, server, 200, "OK", now);
        }
        if let Some(r) = self
            .incoming
            .iter()
            .flatten()
            .find(|r| r.key.matches(m) == Ok(true))
        {
            return s.queue(r.response.bytes(), server, now);
        }
        let rp = match sms::parse(m.body) {
            Ok(p) => p,
            Err(_) => return answer_simple(s, m, server, 400, "Bad Request", now),
        };
        match rp {
            Incoming::Ack { reference, .. } | Incoming::Error { reference, .. } => {
                let matched = self.outgoing.as_ref().is_some_and(|o| {
                    o.reference == reference
                        && Message::datagram(o.tx.wire.bytes())
                            .ok()
                            .is_some_and(|sent| m.header("In-Reply-To") == sent.header("Call-ID"))
                });
                if !matched {
                    return answer_simple(s, m, server, 488, "Not Acceptable Here", now);
                }
                answer_simple(s, m, server, 200, "OK", now)?;
                let slot = self
                    .accepted
                    .iter()
                    .position(|v| v.as_ref().is_none_or(|(_, until)| now >= *until))
                    .ok_or(Error::Busy)?;
                self.accepted[slot] = Some((key, now.saturating_add(32_000)));
                let o = self.outgoing.take().ok_or(Error::Stale)?;
                if matches!(rp, Incoming::Ack { .. }) {
                    self.event(Event::SmsAccepted {
                        ticket: o.ticket,
                        reference: o.tp_reference,
                    });
                } else {
                    self.event(Event::Completed {
                        ticket: o.ticket,
                        result: Err(Error::Rejected),
                    });
                }
                Ok(())
            }
            Incoming::Data {
                reference, tpdu, ..
            } => {
                if !self.enabled {
                    return answer_simple(s, m, server, 480, "Temporarily Unavailable", now);
                }
                let Some(slot) = self.incoming.iter().position(Option::is_none) else {
                    return answer_simple(s, m, server, 503, "Service Unavailable", now);
                };
                let sequence = self.serial.checked_add(1).ok_or(Error::Exhausted)?;
                let token = ReceiptToken::new(subscription, epoch, sequence)?;
                let receipt = if tpdu[0] & 3 == 2 {
                    let report = match gen_telephony::sms::decode_status_report(tpdu) {
                        Ok(report) => report,
                        Err(_) => {
                            return answer_simple(s, m, server, 488, "Not Acceptable Here", now);
                        }
                    };
                    Receipt::Report(ReceivedReport {
                        token,
                        raw_tpdu: OwnedTpdu::new(tpdu)?,
                        report,
                    })
                } else if let Ok(message) = gen_telephony::sms::decode_deliver(tpdu) {
                    Receipt::Sms(ReceivedSms {
                        token,
                        raw_tpdu: OwnedTpdu::new(tpdu)?,
                        message,
                    })
                } else if self.wap {
                    match gen_telephony::sms::binary::decode_wap_deliver(tpdu) {
                        Ok(message) => Receipt::Wap(ReceivedWap {
                            token,
                            raw_tpdu: OwnedTpdu::new(tpdu)?,
                            message,
                        }),
                        Err(_) => {
                            return answer_simple(s, m, server, 488, "Not Acceptable Here", now);
                        }
                    }
                } else {
                    return answer_simple(s, m, server, 488, "Not Acceptable Here", now);
                };
                let call_id = Text::new(required(m, "Call-ID")?).map_err(super::signal_error)?;
                let mut response_wire = Wire::new();
                response_wire.len = response(
                    m,
                    200,
                    "OK",
                    None,
                    None,
                    None,
                    b"",
                    &mut response_wire.bytes,
                )?;
                s.queue(response_wire.bytes(), server, now)?;
                self.serial = sequence;
                self.incoming[slot] = Some(Received {
                    token,
                    key,
                    call_id,
                    reference,
                    response: response_wire,
                    is_wap: matches!(receipt, Receipt::Wap(_)),
                    receipt: Some(receipt),
                    issued: false,
                    ack: None,
                    commit: false,
                    reject: false,
                    until: now.saturating_add(RP_TIMEOUT),
                });
                Ok(())
            }
        }
    }
    pub(super) fn received(&mut self) -> Option<ReceivedSms> {
        if !self.enabled {
            return None;
        }
        for r in self.incoming.iter_mut().flatten() {
            if !r.issued && matches!(r.receipt, Some(Receipt::Sms(_))) {
                r.issued = true;
                if let Some(Receipt::Sms(v)) = r.receipt.take() {
                    return Some(v);
                }
            }
        }
        None
    }
    pub(super) fn report(&mut self) -> Option<ReceivedReport> {
        if !self.enabled {
            return None;
        }
        for r in self.incoming.iter_mut().flatten() {
            if !r.issued && matches!(r.receipt, Some(Receipt::Report(_))) {
                r.issued = true;
                if let Some(Receipt::Report(v)) = r.receipt.take() {
                    return Some(v);
                }
            }
        }
        None
    }
    pub(super) fn wap_push(&mut self) -> Option<ReceivedWap> {
        if !self.enabled || !self.wap {
            return None;
        }
        for r in self.incoming.iter_mut().flatten() {
            if !r.issued && matches!(r.receipt, Some(Receipt::Wap(_))) {
                r.issued = true;
                if let Some(Receipt::Wap(v)) = r.receipt.take() {
                    return Some(v);
                }
            }
        }
        None
    }
    pub(super) fn acknowledge(&mut self, token: ReceiptToken) -> Result<(), Error> {
        let r = self
            .incoming
            .iter_mut()
            .flatten()
            .find(|r| r.token == token)
            .ok_or(Error::Stale)?;
        if !r.issued || r.reject {
            return Err(Error::Forbidden);
        }
        r.commit = true;
        Ok(())
    }
}
fn identity(value: &str) -> Option<&str> {
    let value = value.trim();
    if let Some(rest) = value.strip_prefix('<') {
        rest.strip_suffix('>')
    } else if uri(value).is_ok() {
        Some(value)
    } else {
        None
    }
}
#[allow(clippy::too_many_arguments)]
fn request<D: NetworkDevice, E: EntropySource>(
    profile: &Profile,
    s: &mut Session<D>,
    entropy: &mut E,
    target: &str,
    reply: Option<&str>,
    body: &[u8],
    epoch: u64,
    now: u64,
) -> Result<Tx, Error> {
    let call_id = random::<128, _>(entropy)?;
    let tag = random::<64, _>(entropy)?;
    let via = via(s, entropy)?;
    let mut from = Text::<384>::empty();
    write!(from, "<{}>;tag={}", profile.identity.as_str(), tag.as_str())
        .map_err(|_| Error::Bounds)?;
    let mut to = Text::<300>::empty();
    write!(to, "<{target}>").map_err(|_| Error::Bounds)?;
    let mut wire = Wire::new();
    let mut e =
        Encoder::request(&mut wire.bytes, Method::Message, target).map_err(super::signal_error)?;
    for (name, value) in [
        ("Via", via.as_str()),
        ("From", from.as_str()),
        ("To", to.as_str()),
        ("Call-ID", call_id.as_str()),
        ("CSeq", "1 MESSAGE"),
        ("Max-Forwards", "70"),
        ("Content-Type", "application/vnd.3gpp.sms"),
        ("Content-Transfer-Encoding", "binary"),
    ] {
        e.header(name, value).map_err(super::signal_error)?;
    }
    if let Some(reply) = reply {
        e.header("In-Reply-To", reply)
            .map_err(super::signal_error)?;
    }
    let mut routes = Zeroizing::new([0; 4096]);
    let n = s.service_routes(&mut *routes)?;
    for line in core::str::from_utf8(&routes[..n])
        .map_err(|_| Error::Invalid)?
        .split("\r\n")
        .filter(|s| !s.is_empty())
    {
        let (k, v) = line.split_once(':').ok_or(Error::Invalid)?;
        e.header(k, v.trim()).map_err(super::signal_error)?;
    }
    wire.len = e.finish(body).map_err(super::signal_error)?;
    let key = message_key(&Message::datagram(wire.bytes()).map_err(super::signal_error)?)?;
    let client = ClientTransaction::sent(key.clone(), epoch, Transport::Datagram, now)
        .map_err(super::signal_error)?;
    s.queue(wire.bytes(), false, now)?;
    Ok(Tx {
        wire,
        key,
        client,
        done: false,
    })
}
