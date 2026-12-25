use super::{
    Bearer, Profile,
    contracts::{Card, CardTicket, Uicc},
    network_error, signal_error,
};
use crate::{
    Error, auth,
    dialog::Text,
    digest::{Authenticator, Pending, Request as DigestRequest},
    link::Bootstrap,
    registration::{self, Event},
    security::{Agreement, Parameters, Ports, Role},
    sip::{self, Encoder, Message, Method, StartLine, Transport},
    transaction::{Action, ClientTransaction, Key},
};
use core::{fmt::Write, net::IpAddr};
use gen_hal::services::{EntropySource, NetworkDevice};
use gen_network::resident::{Address, Authority, Channel, DATAGRAM_BYTES, Endpoint, StreamChannel};
use gen_telephony::{Error as HostError, uicc};
use zeroize::{Zeroize, Zeroizing};
const WIRE: usize = 8192;
const TIMEOUT: u64 = 32_000;
const APP_WIRE: usize = 4096;
struct Outgoing {
    bytes: [u8; APP_WIRE],
    len: usize,
    sent: usize,
    server: bool,
}
impl Outgoing {
    const fn empty() -> Self {
        Self {
            bytes: [0; APP_WIRE],
            len: 0,
            sent: 0,
            server: false,
        }
    }
    fn clear(&mut self) {
        self.bytes.zeroize();
        self.len = 0;
        self.sent = 0;
    }
}
impl Drop for Outgoing {
    fn drop(&mut self) {
        self.clear();
    }
}
#[derive(Clone, Copy)]
enum Socket {
    Udp(Channel),
    Tcp(StreamChannel),
}
struct Flow {
    card: Card,
    card_operation: u64,
    authenticator: Authenticator,
    agreement: Option<Agreement>,
    initial: Option<ClientTransaction>,
    pending: Option<(Pending, CardTicket)>,
    card_deadline: Option<u64>,
    cseq: u32,
    call_id: Text<128>,
    tag: Text<64>,
    branch: Text<128>,
    contact: Text<256>,
    via: Text<256>,
    local_port: u16,
    server_port: u16,
    authenticated: bool,
    resync_count: u8,
    parameters: Parameters,
}
pub(super) struct Session<D: NetworkDevice> {
    bearer: Bearer<D>,
    flow: Flow,
    socket: Option<Socket>,
    transport: Transport,
    tx: [u8; WIRE],
    tx_len: usize,
    tx_sent: usize,
    rx: [u8; WIRE],
    rx_len: usize,
    next_retry: Option<u64>,
    server: Option<Channel>,
    read_server: bool,
    application: [u8; WIRE],
    application_len: usize,
    application_server: bool,
    outgoing: [Outgoing; 4],
    queue_read: usize,
    queue_len: usize,
}
fn random_hex<E: EntropySource, const N: usize>(entropy: &mut E) -> Result<Text<N>, HostError> {
    let mut bytes = Zeroizing::new([0; 16]);
    entropy
        .fill(&mut *bytes)
        .map_err(|_| HostError::Unavailable)?;
    let mut text = Text::empty();
    for b in bytes.iter() {
        write!(text, "{b:02x}").map_err(|_| HostError::Exhausted)?;
    }
    Ok(text)
}
fn branch<E: EntropySource>(entropy: &mut E) -> Result<Text<128>, HostError> {
    let token = random_hex::<_, 32>(entropy)?;
    let mut s = Text::empty();
    write!(s, "z9hG4bK{}", token.as_str()).map_err(|_| HostError::Exhausted)?;
    Ok(s)
}
fn address(ip: IpAddr) -> Result<Text<64>, Error> {
    let mut t = Text::empty();
    match ip {
        IpAddr::V4(v) => write!(t, "{v}"),
        IpAddr::V6(v) => write!(t, "[{v}]"),
    }
    .map_err(|_| Error::Capacity)?;
    Ok(t)
}
fn endpoint(ip: IpAddr, port: u16) -> Endpoint {
    Endpoint {
        address: match ip {
            IpAddr::V4(v) => Address::V4(v.octets()),
            IpAddr::V6(v) => Address::V6(v.octets()),
        },
        port,
    }
}
impl Flow {
    fn key(&self) -> Result<Key, Error> {
        Key::new(
            self.branch.as_str(),
            self.call_id.as_str(),
            self.cseq,
            Method::Register,
        )
    }
    fn fields(&mut self, profile: &Profile, local: IpAddr) -> Result<(), Error> {
        let host = address(local)?;
        self.via = Text::empty();
        self.contact = Text::empty();
        let protocol = match profile.transport {
            Transport::Datagram => "UDP",
            Transport::Stream => "TCP",
        };
        write!(
            self.via,
            "SIP/2.0/{protocol} {}:{};branch={}",
            host.as_str(),
            self.local_port,
            self.branch.as_str()
        )
        .map_err(|_| Error::Capacity)?;
        write!(
            self.contact,
            "<sip:ogen@{}:{};transport={}>",
            host.as_str(),
            self.server_port,
            match profile.transport {
                Transport::Datagram => "udp",
                Transport::Stream => "tcp",
            }
        )
        .map_err(|_| Error::Capacity)?;
        Ok(())
    }
    fn initial_wire(
        &self,
        profile: &Profile,
        authorization: Option<&str>,
        output: &mut [u8],
    ) -> Result<usize, Error> {
        let mut e = Encoder::request(output, Method::Register, profile.registrar.as_str())?;
        e.header("Via", self.via.as_str())?;
        e.header("Max-Forwards", "70")?;
        let mut from = Text::<384>::empty();
        write!(
            from,
            "<{}>;tag={}",
            profile.identity.as_str(),
            self.tag.as_str()
        )
        .map_err(|_| Error::Capacity)?;
        e.header("From", from.as_str())?;
        let mut to = Text::<300>::empty();
        write!(to, "<{}>", profile.identity.as_str()).map_err(|_| Error::Capacity)?;
        e.header("To", to.as_str())?;
        e.header("Call-ID", self.call_id.as_str())?;
        let mut cseq = Text::<32>::empty();
        write!(cseq, "{} REGISTER", self.cseq).map_err(|_| Error::Capacity)?;
        e.header("CSeq", cseq.as_str())?;
        let mut contact = Text::<300>::new(self.contact.as_str())?;
        if profile.sms.is_some() {
            write!(contact, ";+g.3gpp.smsip").map_err(|_| Error::Capacity)?;
        }
        e.header("Contact", contact.as_str())?;
        let mut expires = Text::<16>::empty();
        write!(expires, "{}", profile.expires_seconds).map_err(|_| Error::Capacity)?;
        e.header("Expires", expires.as_str())?;
        // Initial IMS REGISTER identifies the user without inventing an AKA proof.
        let mut auth = Text::<1024>::empty();
        write!(auth,"Digest username=\"{}\",realm=\"{}\",nonce=\"\",uri=\"{}\",response=\"\",algorithm=AKAv1-MD5",profile.username.as_str(),profile.realm.as_str(),profile.registrar.as_str()).map_err(|_|Error::Capacity)?;
        e.header("Authorization", authorization.unwrap_or(auth.as_str()))?;
        self.agreement
            .as_ref()
            .ok_or(Error::Missing)?
            .initial_headers(&mut e)?;
        e.finish(b"")
    }
}
impl<D: NetworkDevice> Session<D> {
    pub(super) fn start<E: EntropySource>(
        profile: &Profile,
        bearer: Bearer<D>,
        card: Card,
        card_operation: u64,
        entropy: &mut E,
        now: u64,
    ) -> Result<Self, HostError> {
        let until = now
            .checked_add(TIMEOUT)
            .ok_or(HostError::Exhausted)?
            .min(bearer.expires_ms);
        let mut random = Zeroizing::new([0; 12]);
        entropy
            .fill(&mut *random)
            .map_err(|_| HostError::Unavailable)?;
        let mut spi_c = u32::from_be_bytes(random[..4].try_into().map_err(|_| HostError::Invalid)?);
        let mut spi_s =
            u32::from_be_bytes(random[4..8].try_into().map_err(|_| HostError::Invalid)?);
        // Avoid reserved SPI range; collisions are rejected, never silently reused.
        spi_c |= 0x100;
        spi_s |= 0x100;
        if spi_c == spi_s {
            return Err(HostError::Unavailable);
        }
        let local_port = 40000 + u16::from_be_bytes([random[8], random[9]]) % 10000;
        let server_port = 50000 + u16::from_be_bytes([random[10], random[11]]) % 10000;
        let agreement = Agreement::new(
            Parameters {
                spi_client: spi_c,
                spi_server: spi_s,
                ports: Ports {
                    client: local_port,
                    server: server_port,
                },
            },
            bearer.generation,
            now,
            bearer.expires_ms,
        )
        .map_err(signal_error)?;
        let mut flow = Flow {
            card,
            card_operation,
            authenticator: Authenticator::new(bearer.generation).map_err(signal_error)?,
            agreement: Some(agreement),
            initial: None,
            pending: None,
            card_deadline: None,
            cseq: 1,
            call_id: random_hex(entropy)?,
            tag: random_hex(entropy)?,
            branch: branch(entropy)?,
            contact: Text::empty(),
            via: Text::empty(),
            local_port,
            server_port,
            authenticated: false,
            resync_count: 0,
            parameters: Parameters {
                spi_client: spi_c,
                spi_server: spi_s,
                ports: Ports {
                    client: local_port,
                    server: server_port,
                },
            },
        };
        flow.fields(profile, bearer.local).map_err(signal_error)?;
        bearer
            .security
            .set_time(bearer.generation, now)
            .map_err(signal_error)?;
        bearer
            .security
            .bootstrap(Bootstrap {
                local: bearer.local,
                peer: bearer.peer,
                local_port,
                peer_port: bearer.peer_port,
                key: flow.key().map_err(signal_error)?,
                expires_ms: until,
            })
            .map_err(signal_error)?;
        flow.initial = Some(
            ClientTransaction::sent(
                flow.key().map_err(signal_error)?,
                bearer.generation,
                profile.transport,
                now,
            )
            .map_err(signal_error)?,
        );
        let mut s = Self {
            bearer,
            flow,
            socket: None,
            transport: profile.transport,
            tx: [0; WIRE],
            tx_len: 0,
            tx_sent: 0,
            rx: [0; WIRE],
            rx_len: 0,
            next_retry: None,
            server: None,
            read_server: false,
            application: [0; WIRE],
            application_len: 0,
            application_server: false,
            outgoing: core::array::from_fn(|_| Outgoing::empty()),
            queue_read: 0,
            queue_len: 0,
        };
        s.tx_len = s
            .flow
            .initial_wire(profile, None, &mut s.tx)
            .map_err(signal_error)?;
        s.open(local_port, s.bearer.peer_port, now)?;
        Ok(s)
    }
    fn open(&mut self, local: u16, remote: u16, now: u64) -> Result<(), HostError> {
        self.close_client();
        let peer = endpoint(self.bearer.peer, remote);
        self.socket = Some(match self.transport {
            Transport::Datagram => {
                if self.tx_len > DATAGRAM_BYTES {
                    return Err(HostError::Unsupported);
                }
                Socket::Udp(
                    self.bearer
                        .network
                        .open_datagram(
                            Authority::System,
                            local,
                            peer,
                            Some(self.bearer.expires_ms),
                            now,
                        )
                        .map_err(network_error)?,
                )
            }
            Transport::Stream => Socket::Tcp(
                self.bearer
                    .network
                    .open_stream(Authority::System, local, peer, self.bearer.expires_ms, now)
                    .map_err(network_error)?,
            ),
        });
        self.tx_sent = 0;
        self.rx.zeroize();
        self.rx_len = 0;
        Ok(())
    }
    fn close_client(&mut self) {
        if let Some(s) = self.socket.take() {
            match s {
                Socket::Udp(c) => {
                    let _ = self.bearer.network.close_datagram(c);
                }
                Socket::Tcp(c) => {
                    let _ = self.bearer.network.close_stream(c);
                }
            }
        }
    }
    fn close(&mut self) {
        self.close_client();
        if let Some(c) = self.server.take() {
            let _ = self.bearer.network.close_datagram(c);
        }
    }
    fn send(&mut self, now: u64) -> Result<(), HostError> {
        if self.tx_sent == self.tx_len {
            self.next_retry = None;
            if self.queue_len == 0 {
                return Ok(());
            }
            let slot = &mut self.outgoing[self.queue_read];
            let result = if slot.server {
                self.bearer
                    .network
                    .send_datagram(
                        self.server.ok_or(HostError::Unavailable)?,
                        &slot.bytes[..slot.len],
                        now,
                    )
                    .map(|()| slot.len)
            } else {
                match self.socket.ok_or(HostError::Unavailable)? {
                    Socket::Udp(c) => self
                        .bearer
                        .network
                        .send_datagram(c, &slot.bytes[..slot.len], now)
                        .map(|()| slot.len),
                    Socket::Tcp(c) => {
                        self.bearer
                            .network
                            .write_stream(c, &slot.bytes[slot.sent..slot.len], now)
                    }
                }
            };
            match result {
                Ok(n) => {
                    slot.sent += n;
                    if slot.sent == slot.len {
                        slot.clear();
                        self.queue_read = (self.queue_read + 1) % 4;
                        self.queue_len -= 1;
                    }
                }
                Err(
                    gen_network::resident::Error::Busy | gen_network::resident::Error::Capacity,
                ) => {}
                Err(e) => return Err(network_error(e)),
            }
            self.next_retry = (self.queue_len > 0).then_some(now.saturating_add(1));
            return Ok(());
        }
        let result = match self.socket.ok_or(HostError::Unavailable)? {
            Socket::Udp(c) => self
                .bearer
                .network
                .send_datagram(c, &self.tx[..self.tx_len], now)
                .map(|()| self.tx_len),
            Socket::Tcp(c) => {
                self.bearer
                    .network
                    .write_stream(c, &self.tx[self.tx_sent..self.tx_len], now)
            }
        };
        match result {
            Ok(n) => {
                self.tx_sent += n;
                self.next_retry = (self.tx_sent != self.tx_len).then_some(now.saturating_add(1));
                Ok(())
            }
            Err(gen_network::resident::Error::Capacity | gen_network::resident::Error::Busy) => {
                self.next_retry = Some(now.saturating_add(1));
                Ok(())
            }
            Err(e) => Err(network_error(e)),
        }
    }
    pub(super) fn poll<U: Uicc, E: EntropySource>(
        &mut self,
        profile: &Profile,
        uicc: &mut U,
        entropy: &mut E,
        now: u64,
    ) -> Result<Option<Event>, HostError> {
        if now >= self.bearer.expires_ms {
            return Err(HostError::NoService);
        }
        self.bearer
            .security
            .set_time(self.bearer.generation, now)
            .map_err(signal_error)?;
        self.send(now)?;
        self.bearer.network.poll(now).map_err(network_error)?;
        let from_server =
            self.transport == Transport::Datagram && self.server.is_some() && self.read_server;
        self.read_server = !self.read_server;
        let received = if self.application_len > 0 {
            None
        } else if from_server {
            self.bearer
                .network
                .receive_datagram(
                    self.server.ok_or(HostError::Unavailable)?,
                    &mut self.rx,
                    now,
                )
                .map_err(network_error)?
        } else {
            match self.socket.ok_or(HostError::Unavailable)? {
                Socket::Udp(c) => self.bearer.network.receive_datagram(c, &mut self.rx, now),
                Socket::Tcp(c) => {
                    self.bearer
                        .network
                        .read_stream(c, &mut self.rx[self.rx_len..], now)
                }
            }
            .map_err(network_error)?
        };
        if let Some(n) = received {
            self.rx_len += n;
        }
        if self.rx_len > 0 {
            let decoded = match self.transport {
                Transport::Datagram => Message::datagram(&self.rx[..self.rx_len]),
                Transport::Stream => sip::parse_prefix(&self.rx[..self.rx_len], Transport::Stream),
            };
            match decoded {
                Ok(message) => {
                    let consumed = message.wire_len();
                    let outcome = if message.cseq().map(|(_, m)| m) != Ok(Method::Register) {
                        if self.bearer.security.registered_until().is_none() {
                            return Err(HostError::Forbidden);
                        }
                        self.application[..consumed].copy_from_slice(&self.rx[..consumed]);
                        self.application_len = consumed;
                        self.application_server = from_server;
                        Ok(None)
                    } else if self.flow.authenticated {
                        self.bearer
                            .security
                            .registration_response(&message)
                            .map(Some)
                    } else {
                        Self::challenge(
                            &mut self.flow,
                            profile,
                            &self.bearer,
                            &message,
                            uicc,
                            entropy,
                            now,
                        )
                        .map(|()| None)
                    };
                    self.rx.copy_within(consumed..self.rx_len, 0);
                    self.rx_len -= consumed;
                    self.rx[self.rx_len..].zeroize();
                    match outcome {
                        Ok(Some(event)) => {
                            if matches!(
                                event,
                                Event::Registered { .. } | Event::Rejected(_) | Event::Deregistered
                            ) {
                                self.tx.zeroize();
                                self.tx_len = 0;
                                self.tx_sent = 0;
                            }
                            return Ok(Some(event));
                        }
                        Ok(None) | Err(Error::Stale) | Err(Error::Missing) => {}
                        Err(e) => return Err(signal_error(e)),
                    }
                }
                Err(Error::Incomplete) if self.transport == Transport::Stream => {}
                Err(e) => return Err(signal_error(e)),
            }
        }
        if let Some((_, ticket)) = &self.flow.pending {
            if self.flow.card_deadline.is_some_and(|d| now >= d) {
                uicc.cancel(*ticket);
                return Err(HostError::Timeout);
            }
            let mut output = Zeroizing::new([0u8; 1024]);
            if let Some(reply) = uicc.poll(&mut *output)? {
                if reply.ticket != *ticket || reply.length > output.len() {
                    return Err(HostError::Stale);
                }
                let (pending, card_ticket) = self.flow.pending.take().ok_or(HostError::Stale)?;
                self.flow.card_deadline = None;
                let digest_ticket = pending.ticket();
                let result = uicc::decode_aka(&output[..reply.length]);
                let mut authorization = self
                    .flow
                    .authenticator
                    .complete(
                        pending,
                        digest_ticket,
                        self.bearer.generation,
                        now,
                        result,
                        DigestRequest {
                            username: profile.username.as_str(),
                            method: Method::Register,
                            uri: profile.registrar.as_str(),
                            body: b"",
                        },
                    )
                    .map_err(signal_error)?;
                let _ = card_ticket;
                if authorization.is_resynchronization() {
                    if self.flow.resync_count >= 1 {
                        return Err(HostError::Rejected);
                    }
                    self.flow.resync_count += 1;
                    self.flow.cseq = self
                        .flow
                        .cseq
                        .checked_add(1)
                        .filter(|n| *n < 1 << 31)
                        .ok_or(HostError::Exhausted)?;
                    self.flow.card_operation = self
                        .flow
                        .card_operation
                        .checked_add(1)
                        .filter(|n| n & 0xffff_ffff != 0)
                        .ok_or(HostError::Exhausted)?;
                    self.flow.branch = branch(entropy)?;
                    self.flow
                        .fields(profile, self.bearer.local)
                        .map_err(signal_error)?;
                    self.flow.agreement = Some(
                        Agreement::new(
                            self.flow.parameters,
                            self.bearer.generation,
                            now,
                            self.bearer.expires_ms,
                        )
                        .map_err(signal_error)?,
                    );
                    self.tx.zeroize();
                    self.tx_len = self
                        .flow
                        .initial_wire(profile, Some(authorization.header()), &mut self.tx)
                        .map_err(signal_error)?;
                    if self.transport == Transport::Datagram && self.tx_len > DATAGRAM_BYTES {
                        return Err(HostError::Unsupported);
                    }
                    if self.bearer.security.registered_until().is_none() {
                        self.bearer
                            .security
                            .bootstrap(Bootstrap {
                                local: self.bearer.local,
                                peer: self.bearer.peer,
                                local_port: self.flow.local_port,
                                peer_port: self.bearer.peer_port,
                                key: self.flow.key().map_err(signal_error)?,
                                expires_ms: now.saturating_add(TIMEOUT).min(self.bearer.expires_ms),
                            })
                            .map_err(signal_error)?;
                    }
                    self.flow.initial = Some(
                        ClientTransaction::sent(
                            self.flow.key().map_err(signal_error)?,
                            self.bearer.generation,
                            self.transport,
                            now,
                        )
                        .map_err(signal_error)?,
                    );
                    self.tx_sent = 0;
                    self.next_retry = Some(now);
                    return Ok(None);
                }
                let access = self
                    .flow
                    .agreement
                    .take()
                    .ok_or(HostError::Stale)?
                    .install(
                        self.bearer.generation,
                        now,
                        authorization
                            .take_session_keys()
                            .ok_or(HostError::Rejected)?,
                        self.bearer.local,
                        self.bearer.peer,
                    )
                    .map_err(signal_error)?;
                let route = access.route(Role::Client);
                let server_route = access.route(Role::Server);
                self.flow.cseq = self.flow.cseq.checked_add(1).ok_or(HostError::Exhausted)?;
                self.flow.branch = branch(entropy)?;
                self.flow
                    .fields(profile, self.bearer.local)
                    .map_err(signal_error)?;
                let mut from = Text::<384>::empty();
                write!(
                    from,
                    "<{}>;tag={}",
                    profile.identity.as_str(),
                    self.flow.tag.as_str()
                )
                .map_err(|_| HostError::Exhausted)?;
                let mut to = Text::<300>::empty();
                write!(to, "<{}>", profile.identity.as_str()).map_err(|_| HostError::Exhausted)?;
                self.tx.zeroize();
                self.tx_len = registration::encode(
                    &registration::Request {
                        registrar: profile.registrar.as_str(),
                        via: self.flow.via.as_str(),
                        from: from.as_str(),
                        to: to.as_str(),
                        call_id: self.flow.call_id.as_str(),
                        cseq: self.flow.cseq,
                        contact: self.flow.contact.as_str(),
                        expires_seconds: profile.expires_seconds,
                    },
                    &authorization,
                    &access,
                    &mut self.tx,
                )
                .map_err(signal_error)?;
                self.open(route.source_port, route.destination_port, now)?;
                if self.transport == Transport::Datagram {
                    if let Some(c) = self.server.take() {
                        let _ = self.bearer.network.close_datagram(c);
                    }
                    self.server = Some(
                        self.bearer
                            .network
                            .open_datagram(
                                Authority::System,
                                server_route.source_port,
                                endpoint(self.bearer.peer, server_route.destination_port),
                                Some(self.bearer.expires_ms),
                                now,
                            )
                            .map_err(network_error)?,
                    );
                }
                self.bearer
                    .security
                    .registration_sent(
                        access,
                        authorization,
                        self.flow.key().map_err(signal_error)?,
                        self.flow.contact.as_str(),
                        profile.expires_seconds,
                        self.transport,
                    )
                    .map_err(signal_error)?;
                self.flow.authenticated = true;
                self.flow.initial = None;
            }
        }
        if self.flow.authenticated {
            let event = self
                .bearer
                .security
                .poll_registration()
                .map_err(signal_error)?;
            if event == Event::RefreshRequired {
                self.refresh(profile, entropy, now)?;
                return Ok(None);
            }
            if event == Event::Retransmit {
                self.tx_sent = 0;
                self.next_retry = Some(now);
            }
            return Ok((event != Event::None && event != Event::Retransmit).then_some(event));
        }
        if self.bearer.security.registered_until().is_some() {
            let event = self
                .bearer
                .security
                .poll_registration()
                .map_err(signal_error)?;
            if matches!(event, Event::Expired | Event::OutcomeUnknown) {
                return Ok(Some(event));
            }
        }
        if self.flow.pending.is_none()
            && let Some(initial) = &mut self.flow.initial
        {
            match initial
                .poll(self.bearer.generation, now)
                .map_err(signal_error)?
            {
                Action::Retransmit => {
                    self.tx_sent = 0;
                    self.next_retry = Some(now);
                }
                Action::OutcomeUnknown => return Err(HostError::OutcomeUnknown),
                _ => {}
            }
        }
        Ok(None)
    }
    #[allow(clippy::too_many_arguments)]
    fn challenge<U: Uicc, E: EntropySource>(
        flow: &mut Flow,
        profile: &Profile,
        bearer: &Bearer<D>,
        message: &Message<'_>,
        uicc: &mut U,
        entropy: &mut E,
        now: u64,
    ) -> Result<(), Error> {
        let action =
            flow.initial
                .as_mut()
                .ok_or(Error::Stale)?
                .response(message, bearer.generation, now)?;
        if matches!(action, Action::None | Action::Provisional { .. }) {
            return Ok(());
        }
        if !matches!(message.start, StartLine::Response { status: 401, .. }) {
            return Err(Error::Authentication);
        }
        if flow.pending.is_some() {
            return Err(Error::Stale);
        }
        let challenge = auth::select(
            message
                .headers()
                .filter(|h| h.name.eq_ignore_ascii_case("WWW-Authenticate"))
                .map(|h| h.value),
            auth::Algorithm::AkaV1Md5,
        )?;
        if challenge.realm != profile.realm.as_str() {
            return Err(Error::Authentication);
        }
        // ESP access currently admits AKA-v1 128-bit keys only. Selecting a
        // stronger challenge and then falling back would be a downgrade.
        if challenge.algorithm != auth::Algorithm::AkaV1Md5 {
            return Err(Error::Unsupported);
        }
        let cnonce = random_hex::<_, 32>(entropy).map_err(|_| Error::Authentication)?;
        let deadline = now
            .checked_add(TIMEOUT)
            .ok_or(Error::Exhausted)?
            .min(bearer.expires_ms);
        let pending = flow.authenticator.begin(
            bearer.generation,
            now,
            deadline,
            &challenge,
            cnonce.as_str(),
        )?;
        let ticket = CardTicket {
            card: flow.card,
            operation: flow.card_operation,
        };
        flow.agreement
            .as_mut()
            .ok_or(Error::Stale)?
            .observe_server(
                bearer.generation,
                now,
                pending.ticket(),
                message.header("Security-Server")?.ok_or(Error::Missing)?,
            )?;
        let apdu = uicc::authenticate_aka(flow.card.channel, pending.rand(), pending.autn())
            .map_err(|_| Error::Unsupported)?;
        uicc.begin(ticket, &apdu, deadline)
            .map_err(|_| Error::Authentication)?;
        flow.pending = Some((pending, ticket));
        flow.card_deadline = Some(deadline);
        flow.initial = None;
        Ok(())
    }
    fn refresh<E: EntropySource>(
        &mut self,
        profile: &Profile,
        entropy: &mut E,
        now: u64,
    ) -> Result<(), HostError> {
        let mut random = Zeroizing::new([0; 8]);
        entropy
            .fill(&mut *random)
            .map_err(|_| HostError::Unavailable)?;
        let spi_client =
            u32::from_be_bytes(random[..4].try_into().map_err(|_| HostError::Invalid)?) | 0x100;
        let spi_server =
            u32::from_be_bytes(random[4..].try_into().map_err(|_| HostError::Invalid)?) | 0x100;
        if spi_client == spi_server {
            return Err(HostError::Unavailable);
        }
        self.flow.parameters = Parameters {
            spi_client,
            spi_server,
            ports: Ports {
                client: self.flow.local_port,
                server: self.flow.server_port,
            },
        };
        self.flow.resync_count = 0;
        self.flow.agreement = Some(
            Agreement::new(
                self.flow.parameters,
                self.bearer.generation,
                now,
                self.bearer.expires_ms,
            )
            .map_err(signal_error)?,
        );
        self.flow.card_operation = self
            .flow
            .card_operation
            .checked_add(1)
            .filter(|n| n & 0xffff_ffff != 0)
            .ok_or(HostError::Exhausted)?;
        self.flow.cseq = self
            .flow
            .cseq
            .checked_add(1)
            .filter(|n| *n < 1 << 31)
            .ok_or(HostError::Exhausted)?;
        self.flow.branch = branch(entropy)?;
        self.flow
            .fields(profile, self.bearer.local)
            .map_err(signal_error)?;
        self.tx.zeroize();
        self.tx_len = self
            .flow
            .initial_wire(profile, None, &mut self.tx)
            .map_err(signal_error)?;
        if self.transport == Transport::Datagram && self.tx_len > DATAGRAM_BYTES {
            return Err(HostError::Unsupported);
        }
        self.tx_sent = 0;
        self.next_retry = Some(now);
        self.flow.authenticated = false;
        self.flow.initial = Some(
            ClientTransaction::sent(
                self.flow.key().map_err(signal_error)?,
                self.bearer.generation,
                self.transport,
                now,
            )
            .map_err(signal_error)?,
        );
        Ok(())
    }
    pub(super) fn queue_free(&self) -> usize {
        4 - self.queue_len
    }
    pub(super) fn has_application(&self) -> bool {
        self.application_len > 0
    }
    pub(super) fn take_application(&mut self, out: &mut [u8]) -> Result<(usize, bool), HostError> {
        let n = self.application_len;
        if n == 0 {
            return Err(HostError::Unavailable);
        }
        out.get_mut(..n)
            .ok_or(HostError::Bounds)?
            .copy_from_slice(&self.application[..n]);
        self.application.zeroize();
        self.application_len = 0;
        Ok((n, self.application_server))
    }
    pub(super) fn queue(&mut self, bytes: &[u8], server: bool, now: u64) -> Result<(), HostError> {
        if self
            .bearer
            .security
            .registered_until()
            .is_none_or(|t| now >= t)
        {
            return Err(HostError::NoService);
        }
        if self.queue_len == 4 {
            return Err(HostError::Busy);
        }
        if bytes.len() > APP_WIRE
            || self.transport == Transport::Datagram && bytes.len() > DATAGRAM_BYTES
        {
            return Err(HostError::Bounds);
        }
        Message::datagram(bytes).map_err(signal_error)?;
        if server && self.server.is_none() {
            return Err(HostError::Unsupported);
        }
        let s = &mut self.outgoing[(self.queue_read + self.queue_len) % 4];
        s.bytes[..bytes.len()].copy_from_slice(bytes);
        s.len = bytes.len();
        s.sent = 0;
        s.server = server;
        self.queue_len += 1;
        self.next_retry = Some(now);
        Ok(())
    }
    pub(super) fn local(&self) -> IpAddr {
        self.bearer.local
    }
    pub(super) fn port(&self) -> u16 {
        self.flow.local_port
    }
    pub(super) fn contact(&self) -> &str {
        self.flow.contact.as_str()
    }
    pub(super) fn service_routes(&self, out: &mut [u8]) -> Result<usize, HostError> {
        self.bearer
            .security
            .service_routes(out)
            .map_err(signal_error)
    }
    pub(super) fn registered_until(&self) -> Option<u64> {
        self.bearer.security.registered_until()
    }
    pub(super) fn set_time(&mut self, now: u64) -> Result<(), HostError> {
        self.bearer
            .security
            .set_time(self.bearer.generation, now)
            .map_err(signal_error)
    }
    pub(super) fn deadline(&self) -> Option<u64> {
        self.next_retry
            .into_iter()
            .chain(self.flow.card_deadline)
            .chain(self.flow.initial.as_ref().and_then(|t| t.deadline()))
            .chain(self.bearer.security.deadline())
            .chain(self.bearer.network.next_deadline_ms().ok().flatten())
            .min()
    }
    pub(super) fn revoke<U: Uicc>(&mut self, uicc: &mut U) {
        self.bearer.revoke();
        if let Some((_, ticket)) = self.flow.pending.take() {
            uicc.cancel(ticket);
        }
        self.flow.authenticator.revoke();
        self.close();
        self.tx.zeroize();
        self.rx.zeroize();
        self.application.zeroize();
        for s in &mut self.outgoing {
            s.clear();
        }
        self.queue_len = 0;
    }
}
impl<D: NetworkDevice> Drop for Session<D> {
    fn drop(&mut self) {
        self.bearer.revoke();
        self.close();
        self.tx.zeroize();
        self.rx.zeroize();
        self.application.zeroize();
        for s in &mut self.outgoing {
            s.clear();
        }
        self.queue_len = 0;
    }
}
