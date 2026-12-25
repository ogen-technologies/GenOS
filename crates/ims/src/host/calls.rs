//! One admitted voice dialog, with real asynchronous media observations.
//! Unsupported extensions are refused before media is prepared. Request bytes
//! are retained for retransmission; ACK/CANCEL/BYE do not create a second call.
use super::{Profile, contracts::*, registration::Session};
use crate::{
    dialog::{Dialog, Incoming, Text},
    sdp, server,
    sip::{Encoder, Message, Method, StartLine, Transport},
    transaction::{Action, Cancel, ClientTransaction, Key},
};
use core::{fmt::Write, net::IpAddr};
use gen_hal::services::{EntropySource, NetworkDevice};
use gen_telephony::{Error, service::*};
use zeroize::Zeroize;
const BYTES: usize = 4096;
struct Wire {
    bytes: [u8; BYTES],
    len: usize,
}
impl Wire {
    const fn new() -> Self {
        Self {
            bytes: [0; BYTES],
            len: 0,
        }
    }
    fn slice(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
    fn clear(&mut self) {
        self.bytes.zeroize();
        self.len = 0;
    }
}
impl Drop for Wire {
    fn drop(&mut self) {
        self.clear();
    }
}
struct Tx {
    key: Key,
    owner: ClientTransaction,
    wire: Wire,
}
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Preparing,
    Inviting,
    Incoming,
    Answering,
    Starting,
    Active,
    Held,
    Holding,
    Ending,
    Ended,
}
struct Call {
    id: Option<CallId>,
    subscription: SubscriptionId,
    network_id: u32,
    ticket: Option<Ticket>,
    dial_ticket: Option<Ticket>,
    phase: Phase,
    generation: u64,
    media_generation: u64,
    media_sequence: u64,
    media_pending: Option<(MediaTicket, MediaOperation, u64)>,
    format: MediaFormat,
    event_payload: Option<u8>,
    local: Option<gen_network::resident::Endpoint>,
    peer: Option<gen_network::resident::Endpoint>,
    call_id: Text<128>,
    from: Text<384>,
    to: Text<384>,
    target: Text<256>,
    tag: Text<64>,
    invite: Wire,
    invite_tx: Option<Tx>,
    other_tx: Option<Tx>,
    cancel_tx: Option<Tx>,
    dialog: Option<Dialog>,
    server: Option<server::Transaction>,
    response: Wire,
    incoming: bool,
    cancelled: bool,
    revision: u64,
    last_ack: Wire,
    remote_bye: Option<Key>,
    until: u64,
}
pub(super) struct Owner {
    call: Option<Call>,
    retired: Option<Call>,
    events: [Option<Event>; 8],
    read: usize,
    count: usize,
    serial: u32,
    media_event: Option<MediaEvent>,
}
impl Owner {
    pub(super) fn new() -> Self {
        Self {
            call: None,
            retired: None,
            events: core::array::from_fn(|_| None),
            read: 0,
            count: 0,
            serial: 0,
            media_event: None,
        }
    }
    pub(super) fn supported(cap: MediaCapabilities, transport: Transport) -> bool {
        transport == Transport::Datagram
            && cap.generation != 0
            && cap.max_sessions > 0
            && cap.formats.into_iter().flatten().any(valid_format)
    }
    pub(super) fn pop(&mut self) -> Option<Event> {
        if self.count == 0 {
            return None;
        }
        let e = self.events[self.read].take();
        self.read = (self.read + 1) % 8;
        self.count -= 1;
        e
    }
    pub(super) fn can_receive(&self) -> bool {
        self.count <= 4
    }
    fn event(&mut self, e: Event) -> Result<(), Error> {
        if self.count == 8 {
            return Err(Error::Exhausted);
        }
        self.events[(self.read + self.count) % 8] = Some(e);
        self.count += 1;
        Ok(())
    }
    fn state(&mut self, c: &Call, state: CallState) -> Result<(), Error> {
        if let Some(call) = c.id {
            self.event(Event::CallChanged {
                subscription: c.subscription(),
                modem_epoch: c.generation,
                call,
                state,
                network_id: Some(c.network_id),
            })?;
        }
        Ok(())
    }
    fn completed(
        &mut self,
        ticket: Option<Ticket>,
        result: Result<(), Error>,
    ) -> Result<(), Error> {
        if let Some(ticket) = ticket {
            self.event(Event::Completed { ticket, result })?;
        }
        Ok(())
    }
    pub(super) fn bind(&mut self, id: CallId, network_id: u32) {
        if let Some(c) = &mut self.call
            && c.network_id == network_id
            && c.id.is_none()
        {
            c.id = Some(id);
        }
    }
    pub(super) fn deadline(&self) -> Option<u64> {
        self.call
            .iter()
            .chain(self.retired.iter())
            .flat_map(|c| {
                (!matches!(c.phase, Phase::Active | Phase::Held))
                    .then_some(c.until)
                    .into_iter()
                    .chain(c.media_pending.map(|p| p.2))
                    .chain(c.invite_tx.as_ref().and_then(|t| t.owner.deadline()))
                    .chain(c.other_tx.as_ref().and_then(|t| t.owner.deadline()))
                    .chain(c.cancel_tx.as_ref().and_then(|t| t.owner.deadline()))
                    .chain(c.server.as_ref().and_then(|t| t.deadline()))
            })
            .min()
    }
    pub(super) fn revoke<M: Media>(&mut self, media: &mut M) -> Result<(), Error> {
        self.retired = None;
        self.media_event = None;
        let result = if let Some(c) = self.call.take() {
            media.revoke(c.media_generation)
        } else {
            Ok(())
        };
        self.events.iter_mut().for_each(|e| *e = None);
        self.count = 0;
        result
    }
    pub(super) fn submit<D: NetworkDevice, M: Media, E: EntropySource>(
        &mut self,
        command: Command,
        profile: &Profile,
        session: &mut Session<D>,
        media: &mut M,
        entropy: &mut E,
        now: u64,
    ) -> Result<(), Error> {
        if session.registered_until().is_none_or(|t| t <= now) {
            return Err(Error::NoService);
        }
        if self.count > 4 || session.queue_free() < 3 {
            return Err(Error::Busy);
        }
        match command.kind {
            CommandKind::Dial {
                call,
                number,
                emergency,
            } => {
                if emergency {
                    return Err(Error::Unsupported);
                }
                if self.call.as_ref().is_some_and(|c| c.phase == Phase::Ended) {
                    if self.retired.as_ref().is_some_and(|c| now < c.until) {
                        return Err(Error::Busy);
                    }
                    self.retired = self.call.take();
                }
                if self.call.is_some() {
                    return Err(Error::Busy);
                }
                let caps = media.capabilities();
                if !Self::supported(caps, profile.transport) {
                    return Err(Error::Unsupported);
                }
                let format = caps
                    .formats
                    .into_iter()
                    .flatten()
                    .find(|f| valid_format(*f))
                    .ok_or(Error::Unsupported)?;
                let serial = self.serial.checked_add(1).ok_or(Error::Exhausted)?;
                let tag = random::<64, _>(entropy)?;
                let call_id = random::<128, _>(entropy)?;
                let mut from = Text::empty();
                write!(from, "<{}>;tag={}", profile.identity.as_str(), tag.as_str())
                    .map_err(|_| Error::Bounds)?;
                let mut target = Text::empty();
                write!(
                    target,
                    "sip:{}@{};user=phone",
                    number.as_str(),
                    profile.realm.as_str()
                )
                .map_err(|_| Error::Bounds)?;
                let mut to = Text::empty();
                write!(to, "<{}>", target.as_str()).map_err(|_| Error::Bounds)?;
                let mut c = Call {
                    id: Some(call),
                    subscription: command.ticket.subscription,
                    network_id: serial,
                    ticket: None,
                    dial_ticket: Some(command.ticket),
                    phase: Phase::Preparing,
                    generation: command.ticket.modem_epoch,
                    media_generation: caps.generation,
                    media_sequence: 0,
                    media_pending: None,
                    format,
                    event_payload: caps.telephone_events,
                    local: None,
                    peer: None,
                    call_id,
                    from,
                    to,
                    target,
                    tag,
                    invite: Wire::new(),
                    invite_tx: None,
                    other_tx: None,
                    cancel_tx: None,
                    dialog: None,
                    server: None,
                    response: Wire::new(),
                    incoming: false,
                    cancelled: false,
                    revision: 1,
                    last_ack: Wire::new(),
                    remote_bye: None,
                    until: now.saturating_add(120_000),
                };
                c.media(media, MediaOperation::Prepare { format }, now)?;
                self.serial = serial;
                self.state(&c, CallState::Dialling)?;
                self.call = Some(c);
                Ok(())
            }
            CommandKind::Answer(id)
            | CommandKind::Hangup(id)
            | CommandKind::Hold(id)
            | CommandKind::Resume(id) => {
                let mut c = self.call.take().ok_or(Error::Unavailable)?;
                let mut committed = false;
                let result = (|| {
                    if c.id != Some(id)
                        || c.subscription() != command.ticket.subscription
                        || c.generation != command.ticket.modem_epoch
                    {
                        return Err(Error::Stale);
                    }
                    if c.ticket.is_some() || c.other_tx.is_some() {
                        return Err(Error::Busy);
                    }
                    match command.kind {
                        CommandKind::Answer(_) => {
                            if c.phase != Phase::Incoming {
                                return Err(Error::Invalid);
                            }
                            c.media(media, MediaOperation::Prepare { format: c.format }, now)?;
                            c.phase = Phase::Answering;
                            c.ticket = Some(command.ticket);
                        }
                        CommandKind::Hangup(_) => {
                            // Capture/publication stops synchronously, before CANCEL/BYE delivery.
                            committed = true;
                            c.ticket = Some(command.ticket);
                            media.revoke(c.media_generation)?;
                            c.media_pending = None;
                            c.cancelled = true;
                            c.ticket = Some(command.ticket);
                            if c.incoming && c.dialog.is_none() {
                                c.reject(session, 486, "Busy Here", now)?;
                                self.finish(&mut c, Err(Error::Rejected), now)?;
                            } else if c.dialog.is_some() {
                                if c.dialog
                                    .as_ref()
                                    .is_some_and(|d| d.state() != crate::dialog::State::AwaitingAck)
                                {
                                    c.in_dialog(session, entropy, Method::Bye, None, b"", now)?;
                                }
                                c.phase = Phase::Ending;
                                self.state(&c, CallState::Releasing)?;
                            } else if let Some(tx) = &mut c.invite_tx {
                                if tx.owner.cancel().map_err(super::signal_error)? == Cancel::Send {
                                    c.cancel(session, now)?;
                                }
                                c.phase = Phase::Ending;
                                self.state(&c, CallState::Releasing)?;
                            } else {
                                self.finish(&mut c, Err(Error::Rejected), now)?;
                            }
                        }
                        CommandKind::Hold(_) | CommandKind::Resume(_) => {
                            let held = matches!(command.kind, CommandKind::Hold(_));
                            if (held && c.phase != Phase::Active)
                                || (!held && c.phase != Phase::Held)
                            {
                                return Err(Error::Invalid);
                            }
                            let mut body = [0u8; 1024];
                            let n = c.sdp(
                                &mut body,
                                if held {
                                    sdp::Direction::Inactive
                                } else {
                                    sdp::Direction::SendRecv
                                },
                            )?;
                            c.in_dialog(
                                session,
                                entropy,
                                Method::Invite,
                                Some("application/sdp"),
                                &body[..n],
                                now,
                            )?;
                            body.zeroize();
                            c.phase = Phase::Holding;
                            c.ticket = Some(command.ticket);
                        }
                        _ => return Err(Error::Unsupported),
                    }
                    Ok(())
                })();
                let result = if committed && result.is_err() {
                    // Priority teardown has already acted. Report its failure
                    // asynchronously rather than claim submit sent nothing.
                    self.finish(&mut c, result, now)?;
                    Ok(())
                } else {
                    result
                };
                self.call = Some(c);
                result
            }
            _ => Err(Error::Unsupported),
        }
    }
    pub(super) fn dtmf<M: Media>(
        &mut self,
        ticket: Ticket,
        call: CallId,
        event: u8,
        duration_ms: u16,
        media: &mut M,
        now: u64,
    ) -> Result<(), Error> {
        let c = self.call.as_mut().ok_or(Error::NoService)?;
        if c.id != Some(call)
            || c.subscription != ticket.subscription
            || c.generation != ticket.modem_epoch
        {
            return Err(Error::Stale);
        }
        if c.phase != Phase::Active || c.ticket.is_some() {
            return Err(Error::Busy);
        }
        if c.event_payload.is_none() || event > 15 || !(40..=6000).contains(&duration_ms) {
            return Err(Error::Unsupported);
        }
        c.media(
            media,
            MediaOperation::TelephoneEvent { event, duration_ms },
            now,
        )?;
        c.ticket = Some(ticket);
        Ok(())
    }
    fn finish(&mut self, c: &mut Call, result: Result<(), Error>, now: u64) -> Result<(), Error> {
        self.completed(
            c.dial_ticket.take(),
            if result.is_ok() && !matches!(c.phase, Phase::Active | Phase::Held) {
                Err(Error::Rejected)
            } else {
                result
            },
        )?;
        self.completed(
            c.ticket.take(),
            if c.cancelled && result == Err(Error::Rejected) {
                Ok(())
            } else {
                result
            },
        )?;
        self.state(c, CallState::Ended)?;
        c.phase = Phase::Ended;
        c.cancelled = true;
        c.until = now.saturating_add(32_000);
        c.media_pending = None;
        Ok(())
    }
    pub(super) fn poll<D: NetworkDevice, M: Media, E: EntropySource>(
        &mut self,
        profile: &Profile,
        session: &mut Session<D>,
        media: &mut M,
        entropy: &mut E,
        now: u64,
    ) -> Result<(), Error> {
        // Audio teardown and jitter deadlines are independent of the SIP
        // queue. Retain at most one observation while signalling is busy.
        if self.media_event.is_none() {
            self.media_event = media.poll();
        }
        if self.call.is_none() {
            self.media_event = None;
        }
        if self.count > 4 || session.queue_free() < 3 {
            return Ok(());
        }
        if self.retired.as_ref().is_some_and(|c| now >= c.until) {
            self.retired = None;
        }
        if self.call.as_ref().is_some_and(|c| c.phase == Phase::Ended) && self.retired.is_none() {
            self.retired = self.call.take();
        }
        if let Some(c) = &mut self.retired {
            for tx in [&mut c.invite_tx, &mut c.other_tx, &mut c.cancel_tx]
                .into_iter()
                .flatten()
            {
                if tx
                    .owner
                    .poll(c.generation, now)
                    .map_err(super::signal_error)?
                    == Action::Retransmit
                {
                    session.queue(tx.wire.slice(), false, now)?;
                }
            }
            if let Some(server) = &mut c.server
                && server
                    .poll(c.generation, now)
                    .map_err(super::signal_error)?
                    == server::Action::Retransmit
            {
                session.queue(c.response.slice(), true, now)?;
            }
        }
        if let Some(mut c) = self.call.take() {
            let outcome = (|| {
                if media.capabilities().generation != c.media_generation {
                    return Err(Error::Stale);
                }
                if c.media_pending.is_some_and(|p| now >= p.2) {
                    return Err(Error::Timeout);
                }
                if let Some(event) = self.media_event.take() {
                    match event {
                        MediaEvent::Prepared { ticket, local } => {
                            let Some((expected, MediaOperation::Prepare { .. }, _)) =
                                c.media_pending
                            else {
                                return Err(Error::Stale);
                            };
                            if ticket != expected || local.port == 0 {
                                return Err(Error::Stale);
                            }
                            c.media_pending = None;
                            c.local = Some(local);
                            if c.phase == Phase::Preparing {
                                c.initial(profile, session, entropy, now)?;
                                c.phase = Phase::Inviting;
                            } else if c.phase == Phase::Answering {
                                let invite = Message::datagram(c.invite.slice())
                                    .map_err(super::signal_error)?;
                                c.dialog = Some(
                                    Dialog::accept_invite(
                                        c.generation,
                                        now,
                                        &invite,
                                        c.tag.as_str(),
                                        session.contact(),
                                        1,
                                    )
                                    .map_err(super::signal_error)?,
                                );
                                let mut body = [0; 1024];
                                let n = c.sdp(&mut body, sdp::Direction::SendRecv)?;
                                c.response.len = response(
                                    &invite,
                                    200,
                                    "OK",
                                    Some(c.dialog.as_ref().ok_or(Error::Stale)?.local_identity()),
                                    Some(session.contact()),
                                    Some("application/sdp"),
                                    &body[..n],
                                    &mut c.response.bytes,
                                )?;
                                body.zeroize();
                                session.queue(c.response.slice(), true, now)?;
                                c.server
                                    .as_mut()
                                    .ok_or(Error::Stale)?
                                    .sent(c.generation, now, 200)
                                    .map_err(super::signal_error)?;
                                c.phase = Phase::Starting;
                            } else {
                                return Err(Error::Stale);
                            }
                        }
                        MediaEvent::Completed { ticket, result } => {
                            let Some((expected, operation, _)) = c.media_pending else {
                                return Err(Error::Stale);
                            };
                            if expected != ticket {
                                return Err(Error::Stale);
                            }
                            result?;
                            c.media_pending = None;
                            match operation {
                                MediaOperation::Start { .. } => {
                                    c.phase = Phase::Active;
                                    self.state(&c, CallState::Active)?;
                                    self.completed(c.dial_ticket.take(), Ok(()))?;
                                    self.completed(c.ticket.take(), Ok(()))?;
                                }
                                MediaOperation::Hold(held) => {
                                    c.phase = if held { Phase::Held } else { Phase::Active };
                                    self.state(
                                        &c,
                                        if held {
                                            CallState::Held
                                        } else {
                                            CallState::Active
                                        },
                                    )?;
                                    self.completed(c.ticket.take(), Ok(()))?;
                                }
                                MediaOperation::TelephoneEvent { .. } => {
                                    self.completed(c.ticket.take(), Ok(()))?
                                }
                                MediaOperation::Prepare { .. } => return Err(Error::Invalid),
                            }
                        }
                        MediaEvent::Lost { generation } => {
                            if generation == c.media_generation {
                                return Err(Error::Unavailable);
                            }
                        }
                    }
                }
                for tx in [&mut c.invite_tx, &mut c.other_tx, &mut c.cancel_tx]
                    .into_iter()
                    .flatten()
                {
                    match tx
                        .owner
                        .poll(c.generation, now)
                        .map_err(super::signal_error)?
                    {
                        Action::Retransmit => session.queue(tx.wire.slice(), false, now)?,
                        Action::OutcomeUnknown => return Err(Error::OutcomeUnknown),
                        _ => {}
                    }
                }
                if let Some(server) = &mut c.server {
                    match server
                        .poll(c.generation, now)
                        .map_err(super::signal_error)?
                    {
                        server::Action::Retransmit => {
                            session.queue(c.response.slice(), true, now)?
                        }
                        server::Action::NoAck | server::Action::ApplicationTimeout => {
                            return Err(Error::Timeout);
                        }
                        _ => {}
                    }
                }
                if now >= c.until && !matches!(c.phase, Phase::Active | Phase::Held) {
                    return Err(Error::Timeout);
                }
                Ok(())
            })();
            if let Err(error) = outcome {
                let _ = media.revoke(c.media_generation);
                self.finish(&mut c, Err(error), now)?;
            }
            // Retain ended transactions for bounded duplicate ACK/response handling.
            if c.phase != Phase::Ended || now < c.until {
                self.call = Some(c);
            }
        }
        Ok(())
    }
    // All borrowed owners remain in this one supervisor turn; none is stored.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn receive<D: NetworkDevice, M: Media, E: EntropySource>(
        &mut self,
        message: &Message<'_>,
        server_port: bool,
        profile: &Profile,
        subscription: SubscriptionId,
        generation: u64,
        session: &mut Session<D>,
        media: &mut M,
        entropy: &mut E,
        now: u64,
    ) -> Result<(), Error> {
        if self.count > 4 || session.queue_free() < 3 {
            return Err(Error::Busy);
        }
        if self
            .retired
            .as_ref()
            .is_some_and(|c| message.header("Call-ID") == Ok(Some(c.call_id.as_str())))
        {
            let mut c = self.retired.take().ok_or(Error::Stale)?;
            let result = self.with_call(&mut c, message, server_port, session, media, entropy, now);
            self.retired = Some(c);
            return if result == Err(Error::Stale) {
                Ok(())
            } else {
                result
            };
        }
        if let Some(mut c) = self.call.take() {
            let result = self.with_call(&mut c, message, server_port, session, media, entropy, now);
            self.call = Some(c);
            return if result == Err(Error::Stale) {
                Ok(())
            } else {
                result
            };
        }
        let StartLine::Request {
            method: Method::Invite,
            uri,
        } = message.start
        else {
            return Ok(());
        };
        if !server_port
            || uri != crate::dialog::address(session.contact()).map_err(super::signal_error)?
        {
            return Err(Error::Rejected);
        }
        if !Self::supported(media.capabilities(), profile.transport) {
            return answer_simple(
                session,
                message,
                server_port,
                488,
                "Not Acceptable Here",
                now,
            );
        }
        if message
            .header("Require")
            .map_err(super::signal_error)?
            .is_some()
        {
            return answer_simple(session, message, server_port, 420, "Bad Extension", now);
        }
        let negotiated = negotiate(
            message,
            media.capabilities().formats.into_iter().flatten(),
            media.capabilities().telephone_events,
            sdp::Direction::SendRecv,
        );
        let (format, event_payload, peer) = match negotiated {
            Ok(value) => value,
            Err(_) => {
                return answer_simple(
                    session,
                    message,
                    server_port,
                    488,
                    "Not Acceptable Here",
                    now,
                );
            }
        };
        let network_id = self.serial.checked_add(1).ok_or(Error::Exhausted)?;
        let tag = random::<64, _>(entropy)?;
        let key = message_key(message)?;
        let mut invite = Wire::new();
        let mut temp = [0; BYTES]; // re-encode to retain exact parsed request without an exposed raw borrow
        let n = copy_message(message, &mut temp)?;
        invite.bytes[..n].copy_from_slice(&temp[..n]);
        invite.len = n;
        temp.zeroize();
        let mut c = Call {
            id: None,
            subscription,
            network_id,
            ticket: None,
            dial_ticket: None,
            phase: Phase::Incoming,
            generation,
            media_generation: media.capabilities().generation,
            media_sequence: 0,
            media_pending: None,
            format,
            event_payload,
            local: None,
            peer: Some(peer),
            call_id: Text::new(required(message, "Call-ID")?).map_err(super::signal_error)?,
            from: Text::new(required(message, "To")?).map_err(super::signal_error)?,
            to: Text::new(required(message, "From")?).map_err(super::signal_error)?,
            target: Text::new(uri).map_err(super::signal_error)?,
            tag,
            invite,
            invite_tx: None,
            other_tx: None,
            cancel_tx: None,
            dialog: None,
            server: Some(
                server::Transaction::received(
                    key,
                    generation,
                    Transport::Datagram,
                    now,
                    now.saturating_add(60_000),
                )
                .map_err(super::signal_error)?,
            ),
            response: Wire::new(),
            incoming: true,
            cancelled: false,
            revision: 1,
            last_ack: Wire::new(),
            remote_bye: None,
            until: now.saturating_add(120_000),
        };
        write!(c.from, ";tag={}", c.tag.as_str()).map_err(|_| Error::Bounds)?;
        c.response.len = response(
            message,
            180,
            "Ringing",
            Some(c.from.as_str()),
            None,
            None,
            b"",
            &mut c.response.bytes,
        )?;
        session.queue(c.response.slice(), true, now)?;
        c.server
            .as_mut()
            .ok_or(Error::Stale)?
            .sent(generation, now, 180)
            .map_err(super::signal_error)?;
        self.event(Event::IncomingCall {
            subscription,
            modem_epoch: generation,
            network_id,
        })?;
        self.serial = network_id;
        self.call = Some(c);
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn with_call<D: NetworkDevice, M: Media, E: EntropySource>(
        &mut self,
        c: &mut Call,
        m: &Message<'_>,
        server_port: bool,
        s: &mut Session<D>,
        media: &mut M,
        entropy: &mut E,
        now: u64,
    ) -> Result<(), Error> {
        match m.start {
            StartLine::Response { .. } => {
                if let Some(tx) = &mut c.cancel_tx
                    && tx.key.matches(m).map_err(super::signal_error)?
                {
                    let _ = tx
                        .owner
                        .response(m, c.generation, now)
                        .map_err(super::signal_error)?;
                    return Ok(());
                }
                if let Some(tx) = &mut c.other_tx
                    && tx.key.matches(m).map_err(super::signal_error)?
                {
                    let action = tx
                        .owner
                        .response(m, c.generation, now)
                        .map_err(super::signal_error)?;
                    match action {
                        Action::Final { status: 200..=299 } => {
                            let _ = media.revoke(c.media_generation);
                            self.finish(c, Ok(()), now)?;
                            c.other_tx = None;
                        }
                        Action::Final { .. } | Action::AckFailure { .. } => {
                            if tx.key.method == Method::Invite {
                                let wire = transaction_response_request(&tx.wire, m, Method::Ack)?;
                                s.queue(wire.slice(), false, now)?;
                                let request = Message::datagram(tx.wire.slice())
                                    .map_err(super::signal_error)?;
                                let was_active = sdp::parse(
                                    core::str::from_utf8(request.body)
                                        .map_err(|_| Error::Invalid)?,
                                )
                                .map_err(super::signal_error)?
                                .direction
                                    == sdp::Direction::Inactive;
                                c.phase = if was_active {
                                    Phase::Active
                                } else {
                                    Phase::Held
                                };
                            } else {
                                // A rejected BYE cannot revive already revoked
                                // capture/playback or declare the call Active.
                                self.finish(c, Err(Error::OutcomeUnknown), now)?;
                                c.other_tx = None;
                                return Ok(());
                            }
                            self.completed(c.ticket.take(), Err(Error::Rejected))?;
                            if let Some(d) = &mut c.dialog {
                                d.cancel_refresh();
                            }
                            c.other_tx = None;
                        }
                        Action::AckSuccess { .. } => {
                            let held = c.phase == Phase::Holding
                                && c.media_pending.is_none()
                                && c.dialog.as_ref().is_some();
                            let hold_request =
                                Message::datagram(tx.wire.slice()).map_err(super::signal_error)?;
                            let requested = sdp::parse(
                                core::str::from_utf8(hold_request.body)
                                    .map_err(|_| Error::Invalid)?,
                            )
                            .map_err(super::signal_error)?
                            .direction
                                == sdp::Direction::Inactive;
                            let negotiated = negotiate(
                                m,
                                [c.format].into_iter(),
                                c.event_payload,
                                if requested {
                                    sdp::Direction::Inactive
                                } else {
                                    sdp::Direction::SendRecv
                                },
                            );
                            let d = c.dialog.as_mut().ok_or(Error::Stale)?;
                            d.refresh_target(c.generation, now, m, &tx.key)
                                .map_err(super::signal_error)?;
                            let via = via(s, entropy)?;
                            let mut ack = Wire::new();
                            ack.len = d
                                .encode(
                                    c.generation,
                                    now,
                                    Method::Ack,
                                    via.as_str(),
                                    None,
                                    b"",
                                    &mut ack.bytes,
                                )
                                .map_err(super::signal_error)?;
                            s.queue(ack.slice(), false, now)?;
                            if !held {
                                return Err(Error::Stale);
                            }
                            let peer = negotiated.ok().map(|(_, _, peer)| peer);
                            if c.peer != peer {
                                // A refresh may not silently retarget an admitted
                                // RTP socket. Complete SIP ACK, then close this
                                // dialog until peer migration is implemented.
                                let _ = media.revoke(c.media_generation);
                                self.completed(c.ticket.take(), Err(Error::Unsupported))?;
                                c.in_dialog(s, entropy, Method::Bye, None, b"", now)?;
                                c.phase = Phase::Ending;
                                return Ok(());
                            }
                            c.media(media, MediaOperation::Hold(requested), now)?;
                            c.other_tx = None;
                        }
                        _ => {}
                    }
                    return Ok(());
                }
                let Some(tx) = &mut c.invite_tx else {
                    return Ok(());
                };
                if !tx.key.matches(m).map_err(super::signal_error)? {
                    return Ok(());
                }
                match tx
                    .owner
                    .response(m, c.generation, now)
                    .map_err(super::signal_error)?
                {
                    Action::Provisional {
                        status,
                        send_cancel,
                    } => {
                        if status == 180 && !c.cancelled {
                            self.state(c, CallState::Alerting)?;
                        }
                        if send_cancel {
                            c.cancel(s, now)?;
                        }
                    }
                    Action::AckFailure { .. } => {
                        let ack = transaction_response_request(&tx.wire, m, Method::Ack)?;
                        s.queue(ack.slice(), false, now)?;
                        let _ = media.revoke(c.media_generation);
                        if c.phase != Phase::Ended {
                            self.finish(c, Err(Error::Rejected), now)?;
                        }
                    }
                    Action::AckSuccess { terminate_dialog } => {
                        let invite =
                            Message::datagram(c.invite.slice()).map_err(super::signal_error)?;
                        let mut dialog =
                            Dialog::from_success(c.generation, now, &invite, m, &tx.key)
                                .map_err(super::signal_error)?;
                        let via = via(s, entropy)?;
                        let mut ack = Wire::new();
                        ack.len = dialog
                            .encode(
                                c.generation,
                                now,
                                Method::Ack,
                                via.as_str(),
                                None,
                                b"",
                                &mut ack.bytes,
                            )
                            .map_err(super::signal_error)?;
                        s.queue(ack.slice(), false, now)?;
                        if c.dialog.is_some() {
                            if c.to.as_str() == required(m, "To")? {
                                return Ok(());
                            }
                            // A fork is ACKed and explicitly rejected without replacing active media.
                            let mut bye = Wire::new();
                            bye.len = dialog
                                .encode(
                                    c.generation,
                                    now,
                                    Method::Bye,
                                    via.as_str(),
                                    None,
                                    b"",
                                    &mut bye.bytes,
                                )
                                .map_err(super::signal_error)?;
                            s.queue(bye.slice(), false, now)?;
                            return Ok(());
                        }
                        c.to = Text::new(required(m, "To")?).map_err(super::signal_error)?;
                        c.dialog = Some(dialog);
                        c.last_ack = ack;
                        let negotiated = negotiate(
                            m,
                            [c.format].into_iter(),
                            c.event_payload,
                            sdp::Direction::SendRecv,
                        );
                        if terminate_dialog || c.cancelled || negotiated.is_err() {
                            c.in_dialog(s, entropy, Method::Bye, None, b"", now)?;
                            c.phase = Phase::Ending;
                            let _ = media.revoke(c.media_generation);
                            return Ok(());
                        }
                        let (format, event, peer) = negotiated?;
                        c.format = format;
                        c.event_payload = event;
                        c.peer = Some(peer);
                        c.phase = Phase::Starting;
                        c.media(media, MediaOperation::Start { peer }, now)?;
                    }
                    Action::OutcomeUnknown => {
                        let _ = media.revoke(c.media_generation);
                        self.finish(c, Err(Error::OutcomeUnknown), now)?;
                    }
                    _ => {}
                }
            }
            StartLine::Request { method, .. } => {
                if method == Method::Bye
                    && c.remote_bye
                        .as_ref()
                        .is_some_and(|k| k.matches(m) == Ok(true))
                {
                    s.queue(c.response.slice(), server_port, now)?;
                    return Ok(());
                }
                if method == Method::Ack && c.incoming && c.dialog.is_none() {
                    if let Some(tx) = &mut c.server {
                        let _ = tx.ack_failure(c.generation, now, m);
                    }
                    return Ok(());
                }
                if method == Method::Invite
                    && c.incoming
                    && c.server.as_mut().is_some_and(|tx| {
                        tx.duplicate(c.generation, now, m).ok() == Some(server::Action::Retransmit)
                    })
                {
                    s.queue(c.response.slice(), true, now)?;
                    return Ok(());
                }
                if method == Method::Cancel
                    && c.incoming
                    && c.server
                        .as_mut()
                        .is_some_and(|tx| tx.cancel(c.generation, now, m).is_ok())
                {
                    answer_simple(s, m, server_port, 200, "OK", now)?;
                    if c.dialog.is_none() {
                        c.cancelled = true;
                        c.reject(s, 487, "Request Terminated", now)?;
                        let _ = media.revoke(c.media_generation);
                        self.finish(c, Err(Error::Rejected), now)?;
                    }
                    return Ok(());
                }
                let Some(dialog) = &mut c.dialog else {
                    return answer_simple(s, m, server_port, 486, "Busy Here", now);
                };
                match dialog
                    .incoming(c.generation, now, m)
                    .map_err(super::signal_error)?
                {
                    Incoming::Ack => {
                        if let Some(server) = &mut c.server {
                            server
                                .acknowledged_success(c.generation, now)
                                .map_err(super::signal_error)?;
                        }
                        if c.cancelled && c.phase == Phase::Ending {
                            c.in_dialog(s, entropy, Method::Bye, None, b"", now)?;
                        } else if c.phase == Phase::Starting {
                            c.media(
                                media,
                                MediaOperation::Start {
                                    peer: c.peer.ok_or(Error::Stale)?,
                                },
                                now,
                            )?;
                        }
                    }
                    Incoming::RemoteBye => {
                        c.response.len =
                            response(m, 200, "OK", None, None, None, b"", &mut c.response.bytes)?;
                        s.queue(c.response.slice(), server_port, now)?;
                        c.remote_bye = Some(message_key(m)?);
                        c.server = None;
                        dialog.terminate();
                        let _ = media.revoke(c.media_generation);
                        self.finish(c, Ok(()), now)?;
                    }
                    Incoming::Duplicate => {
                        if method == Method::Bye {
                            answer_simple(s, m, server_port, 200, "OK", now)?;
                        }
                    }
                    Incoming::New(Method::Invite | Method::Update) => {
                        answer_simple(s, m, server_port, 488, "Not Acceptable Here", now)?;
                    }
                    Incoming::New(_) => {
                        answer_simple(s, m, server_port, 501, "Not Implemented", now)?
                    }
                }
            }
        }
        Ok(())
    }
}
impl Call {
    fn subscription(&self) -> SubscriptionId {
        self.subscription
    }
    fn media<M: Media>(
        &mut self,
        media: &mut M,
        op: MediaOperation,
        now: u64,
    ) -> Result<(), Error> {
        if self.media_pending.is_some() {
            return Err(Error::Busy);
        }
        let operation = self.media_sequence.checked_add(1).ok_or(Error::Exhausted)?;
        let ticket = MediaTicket {
            generation: self.media_generation,
            dialog: u64::from(self.network_id),
            operation,
        };
        media.submit(ticket, op)?;
        self.media_sequence = operation;
        self.media_pending = Some((ticket, op, now.saturating_add(5000)));
        Ok(())
    }
    fn sdp(&self, out: &mut [u8], direction: sdp::Direction) -> Result<usize, Error> {
        let local = self.local.ok_or(Error::Stale)?;
        let formats = [
            sdp::Format {
                payload: self.format.payload,
                encoding: Some(encoding(self.format.codec)),
                clock_hz: Some(self.format.clock_hz),
                channels: 1,
                parameters: None,
            },
            sdp::Format {
                payload: self.event_payload.unwrap_or(101),
                encoding: Some("telephone-event"),
                clock_hz: Some(self.format.clock_hz),
                channels: 1,
                parameters: Some("0-15"),
            },
        ];
        let description = sdp::Description {
            session_id: u64::from(self.network_id),
            revision: self.revision,
            address: match local.address {
                gen_network::resident::Address::V4(a) => sdp::Address::V4(a.into()),
                gen_network::resident::Address::V6(a) => sdp::Address::V6(a.into()),
            },
            port: local.port,
            profile: sdp::Profile::Avp,
            direction,
            packet_time_ms: Some(self.format.packet_ms),
            formats: &formats[..if self.event_payload.is_some() { 2 } else { 1 }],
        };
        Ok(sdp::encode(&description, out)
            .map_err(super::signal_error)?
            .len())
    }
    fn initial<D: NetworkDevice, E: EntropySource>(
        &mut self,
        _profile: &Profile,
        s: &mut Session<D>,
        entropy: &mut E,
        now: u64,
    ) -> Result<(), Error> {
        let via = via(s, entropy)?;
        let mut body = [0; 1024];
        let n = self.sdp(&mut body, sdp::Direction::SendRecv)?;
        let mut wire = Wire::new();
        let mut e = Encoder::request(&mut wire.bytes, Method::Invite, self.target.as_str())
            .map_err(super::signal_error)?;
        e.header("Via", via.as_str()).map_err(super::signal_error)?;
        e.header("From", self.from.as_str())
            .map_err(super::signal_error)?;
        e.header("To", self.to.as_str())
            .map_err(super::signal_error)?;
        e.header("Call-ID", self.call_id.as_str())
            .map_err(super::signal_error)?;
        e.header("CSeq", "1 INVITE").map_err(super::signal_error)?;
        e.header("Contact", s.contact())
            .map_err(super::signal_error)?;
        e.header("Max-Forwards", "70")
            .map_err(super::signal_error)?;
        let mut routes = [0; 4096];
        let count = s.service_routes(&mut routes)?;
        for line in core::str::from_utf8(&routes[..count])
            .map_err(|_| Error::Invalid)?
            .split("\r\n")
            .filter(|s| !s.is_empty())
        {
            let (name, value) = line.split_once(':').ok_or(Error::Invalid)?;
            e.header(name, value.trim()).map_err(super::signal_error)?;
        }
        e.header("Content-Type", "application/sdp")
            .map_err(super::signal_error)?;
        wire.len = e.finish(&body[..n]).map_err(super::signal_error)?;
        body.zeroize();
        routes.zeroize();
        let key = message_key(&Message::datagram(wire.slice()).map_err(super::signal_error)?)?;
        s.queue(wire.slice(), false, now)?;
        self.invite.bytes[..wire.len].copy_from_slice(wire.slice());
        self.invite.len = wire.len;
        self.invite_tx = Some(Tx {
            owner: ClientTransaction::sent(key.clone(), self.generation, Transport::Datagram, now)
                .map_err(super::signal_error)?,
            key,
            wire,
        });
        Ok(())
    }
    fn in_dialog<D: NetworkDevice, E: EntropySource>(
        &mut self,
        s: &mut Session<D>,
        entropy: &mut E,
        method: Method,
        content_type: Option<&str>,
        body: &[u8],
        now: u64,
    ) -> Result<(), Error> {
        let via = via(s, entropy)?;
        let mut wire = Wire::new();
        wire.len = self
            .dialog
            .as_mut()
            .ok_or(Error::Stale)?
            .encode(
                self.generation,
                now,
                method,
                via.as_str(),
                content_type,
                body,
                &mut wire.bytes[..gen_network::resident::DATAGRAM_BYTES],
            )
            .map_err(super::signal_error)?;
        let key = message_key(&Message::datagram(wire.slice()).map_err(super::signal_error)?)?;
        s.queue(wire.slice(), false, now)?;
        self.other_tx = Some(Tx {
            owner: ClientTransaction::sent(key.clone(), self.generation, Transport::Datagram, now)
                .map_err(super::signal_error)?,
            key,
            wire,
        });
        self.revision = self.revision.checked_add(1).ok_or(Error::Exhausted)?;
        Ok(())
    }
    fn cancel<D: NetworkDevice>(&mut self, s: &mut Session<D>, now: u64) -> Result<(), Error> {
        let invite = Message::datagram(self.invite.slice()).map_err(super::signal_error)?;
        let wire = transaction_response_request(&self.invite, &invite, Method::Cancel)?;
        let key = message_key(&Message::datagram(wire.slice()).map_err(super::signal_error)?)?;
        s.queue(wire.slice(), false, now)?;
        self.cancel_tx = Some(Tx {
            owner: ClientTransaction::sent(key.clone(), self.generation, Transport::Datagram, now)
                .map_err(super::signal_error)?,
            key,
            wire,
        });
        Ok(())
    }
    fn reject<D: NetworkDevice>(
        &mut self,
        s: &mut Session<D>,
        status: u16,
        reason: &str,
        now: u64,
    ) -> Result<(), Error> {
        let invite = Message::datagram(self.invite.slice()).map_err(super::signal_error)?;
        self.response.len = response(
            &invite,
            status,
            reason,
            None,
            None,
            None,
            b"",
            &mut self.response.bytes,
        )?;
        s.queue(self.response.slice(), true, now)?;
        self.server
            .as_mut()
            .ok_or(Error::Stale)?
            .sent(self.generation, now, status)
            .map_err(super::signal_error)?;
        Ok(())
    }
}
fn valid_format(f: MediaFormat) -> bool {
    f.payload < 128
        && f.packet_ms == 20
        && matches!((f.codec, f.clock_hz), (Codec::Pcmu | Codec::Pcma, 8000))
}
fn encoding(c: Codec) -> &'static str {
    match c {
        Codec::Pcmu => "PCMU",
        Codec::Pcma => "PCMA",
        Codec::AmrNb => "AMR",
        Codec::AmrWb => "AMR-WB",
    }
}
fn negotiate(
    m: &Message<'_>,
    formats: impl Iterator<Item = MediaFormat>,
    event: Option<u8>,
    direction: sdp::Direction,
) -> Result<(MediaFormat, Option<u8>, gen_network::resident::Endpoint), Error> {
    if m.header("Require").map_err(super::signal_error)?.is_some()
        || m.header("Content-Type").map_err(super::signal_error)? != Some("application/sdp")
    {
        return Err(Error::Unsupported);
    }
    let s = sdp::parse(core::str::from_utf8(m.body).map_err(|_| Error::Invalid)?)
        .map_err(super::signal_error)?;
    if s.port == 0
        || s.profile != sdp::Profile::Avp
        || s.direction != direction
        || s.packet_time_ms.is_some_and(|t| t != 20)
    {
        return Err(Error::Unsupported);
    }
    let format = formats
        .filter(|f| valid_format(*f))
        .find(|f| {
            s.format(f.payload).is_some_and(|r| {
                (r.encoding
                    .is_some_and(|e| e.eq_ignore_ascii_case(encoding(f.codec)))
                    && r.clock_hz == Some(f.clock_hz)
                    && r.channels == 1)
                    || (r.encoding.is_none()
                        && r.clock_hz.is_none()
                        && matches!((f.codec, f.payload), (Codec::Pcmu, 0) | (Codec::Pcma, 8)))
            })
        })
        .ok_or(Error::Unsupported)?;
    let address = match s.address {
        sdp::Address::V4(a) => {
            if a.is_unspecified() || a.is_multicast() {
                return Err(Error::Invalid);
            }
            gen_network::resident::Address::V4(a.octets())
        }
        sdp::Address::V6(a) => {
            if a.is_unspecified() || a.is_multicast() {
                return Err(Error::Invalid);
            }
            gen_network::resident::Address::V6(a.octets())
        }
    };
    let event = event.filter(|p| {
        s.format(*p).is_some_and(|f| {
            f.encoding == Some("telephone-event")
                && f.clock_hz == Some(format.clock_hz)
                && f.parameters == Some("0-15")
        })
    });
    Ok((
        format,
        event,
        gen_network::resident::Endpoint {
            address,
            port: s.port,
        },
    ))
}
pub(super) fn random<const N: usize, E: EntropySource>(e: &mut E) -> Result<Text<N>, Error> {
    let mut bytes = [0; 16];
    e.fill(&mut bytes).map_err(|_| Error::Unavailable)?;
    let mut t = Text::empty();
    for b in bytes {
        write!(t, "{b:02x}").map_err(|_| Error::Bounds)?;
    }
    bytes.zeroize();
    Ok(t)
}
pub(super) fn via<D: NetworkDevice, E: EntropySource>(
    s: &Session<D>,
    e: &mut E,
) -> Result<Text<256>, Error> {
    let token = random::<64, _>(e)?;
    let mut via = Text::empty();
    match s.local() {
        IpAddr::V4(a) => write!(
            via,
            "SIP/2.0/UDP {a}:{};branch=z9hG4bK{}",
            s.port(),
            token.as_str()
        ),
        IpAddr::V6(a) => write!(
            via,
            "SIP/2.0/UDP [{a}]:{};branch=z9hG4bK{}",
            s.port(),
            token.as_str()
        ),
    }
    .map_err(|_| Error::Bounds)?;
    Ok(via)
}
pub(super) fn required<'a>(m: &Message<'a>, name: &str) -> Result<&'a str, Error> {
    m.header(name)
        .map_err(super::signal_error)?
        .ok_or(Error::Invalid)
}
pub(super) fn message_key(m: &Message<'_>) -> Result<Key, Error> {
    let branch = m
        .top_via()
        .ok_or(Error::Invalid)?
        .split(';')
        .find_map(|v| v.strip_prefix("branch="))
        .ok_or(Error::Invalid)?;
    let (cseq, method) = m.cseq().map_err(super::signal_error)?;
    Key::new(branch, required(m, "Call-ID")?, cseq, method).map_err(super::signal_error)
}
#[allow(clippy::too_many_arguments)]
pub(super) fn response(
    m: &Message<'_>,
    status: u16,
    reason: &str,
    to: Option<&str>,
    contact: Option<&str>,
    content_type: Option<&str>,
    body: &[u8],
    out: &mut [u8],
) -> Result<usize, Error> {
    let mut e = Encoder::response(out, status, reason).map_err(super::signal_error)?;
    for h in m.headers().filter(|h| h.name.eq_ignore_ascii_case("Via")) {
        e.header(h.name, h.value).map_err(super::signal_error)?;
    }
    for name in ["From", "Call-ID", "CSeq"] {
        e.header(name, required(m, name)?)
            .map_err(super::signal_error)?;
    }
    e.header("To", to.unwrap_or(required(m, "To")?))
        .map_err(super::signal_error)?;
    if let Some(c) = contact {
        e.header("Contact", c).map_err(super::signal_error)?;
    }
    if let Some(t) = content_type {
        e.header("Content-Type", t).map_err(super::signal_error)?;
    }
    e.finish(body).map_err(super::signal_error)
}
pub(super) fn answer_simple<D: NetworkDevice>(
    s: &mut Session<D>,
    m: &Message<'_>,
    server: bool,
    status: u16,
    reason: &str,
    now: u64,
) -> Result<(), Error> {
    let mut wire = Wire::new();
    wire.len = response(m, status, reason, None, None, None, b"", &mut wire.bytes)?;
    s.queue(wire.slice(), server, now)
}
fn transaction_response_request(
    invite: &Wire,
    response: &Message<'_>,
    method: Method,
) -> Result<Wire, Error> {
    let request = Message::datagram(invite.slice()).map_err(super::signal_error)?;
    let StartLine::Request { uri, .. } = request.start else {
        return Err(Error::Invalid);
    };
    let mut wire = Wire::new();
    let mut e = Encoder::request(&mut wire.bytes, method, uri).map_err(super::signal_error)?;
    for name in ["Via", "From", "Call-ID"] {
        e.header(name, required(&request, name)?)
            .map_err(super::signal_error)?;
    }
    e.header("To", required(response, "To")?)
        .map_err(super::signal_error)?;
    let mut cseq = Text::<32>::empty();
    write!(
        cseq,
        "{} {}",
        request.cseq().map_err(super::signal_error)?.0,
        method.as_str()
    )
    .map_err(|_| Error::Bounds)?;
    e.header("CSeq", cseq.as_str())
        .map_err(super::signal_error)?;
    e.header("Max-Forwards", "70")
        .map_err(super::signal_error)?;
    for h in request
        .headers()
        .filter(|h| h.name.eq_ignore_ascii_case("Route"))
    {
        e.header(h.name, h.value).map_err(super::signal_error)?;
    }
    wire.len = e.finish(b"").map_err(super::signal_error)?;
    Ok(wire)
}
fn copy_message(m: &Message<'_>, out: &mut [u8]) -> Result<usize, Error> {
    let StartLine::Request { method, uri } = m.start else {
        return Err(Error::Invalid);
    };
    let mut e = Encoder::request(out, method, uri).map_err(super::signal_error)?;
    for h in m
        .headers()
        .filter(|h| !crate::sip::header_name_eq(h.name, "Content-Length"))
    {
        e.header(h.name, h.value).map_err(super::signal_error)?;
    }
    e.finish(m.body).map_err(super::signal_error)
}
