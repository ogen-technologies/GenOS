//! Host IMS backend over the actual resident ESP link and ticketed UICC/PDP.
//! Poll budgets: one PDP event, one card response, one SIP message, one network
//! budget per invocation. Unsupported procedures fail before sending anything.
pub mod audio;
mod calls;
pub mod contracts;
pub mod media;
mod registration;
pub mod sms;
use crate::{
    Error as SignalError,
    dialog::Text,
    link::{ESP_HEADROOM, Security},
    sip::Transport,
};
use contracts::{AccessEvent, NetworkMedia, Observation, Pdp, Uicc, UnavailableMedia};
use core::net::IpAddr;
use gen_hal::services::{EntropySource, NetworkDevice};
use gen_network::{
    protected,
    resident::{Configuration, Epochs, NetworkOwner, SharedNetwork},
};
use gen_telephony::service::{
    Backend, Capabilities, Command, CommandKind, Event, Registration, SimState,
    SubscriptionDescriptor, Ticket,
};
use gen_telephony::{Error, SubscriptionId};

pub struct Profile {
    registrar: Text<256>,
    username: Text<256>,
    identity: Text<256>,
    realm: Text<256>,
    sms: Option<sms::Configuration>,
    pub transport: Transport,
    pub expires_seconds: u32,
}
impl Profile {
    /// Enable SMS only with explicit UICC/carrier addressing. UDP signalling
    /// supports the inbound server port required by this actor.
    pub fn with_sms(mut self, sms: sms::Configuration) -> Result<Self, SignalError> {
        if self.transport != Transport::Datagram {
            return Err(SignalError::Unsupported);
        }
        self.sms = Some(sms);
        Ok(self)
    }
    pub fn new(
        registrar: &str,
        username: &str,
        identity: &str,
        realm: &str,
        transport: Transport,
        expires_seconds: u32,
    ) -> Result<Self, SignalError> {
        if !registrar.starts_with("sip:")
            || !identity.starts_with("sip:")
            || username.contains(['"', '\\'])
            || realm.contains(['"', '\\'])
            || !(60..=86400).contains(&expires_seconds)
        {
            return Err(SignalError::Syntax);
        }
        Ok(Self {
            registrar: Text::new(registrar)?,
            username: Text::new(username)?,
            identity: Text::new(identity)?,
            realm: Text::new(realm)?,
            sms: None,
            transport,
            expires_seconds,
        })
    }
}
/// Admitted PDP link; construction binds the transform and protocol owner to
/// the same security handle. No caller can pair a clear socket with this owner.
pub struct Bearer<D: NetworkDevice> {
    network: SharedNetwork<protected::Device<D, Security>>,
    security: Security,
    local: IpAddr,
    peer: IpAddr,
    peer_port: u16,
    generation: u64,
    expires_ms: u64,
}
impl<D: NetworkDevice> Bearer<D> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        device: D,
        config: Configuration,
        local: IpAddr,
        pcscf: IpAddr,
        pcscf_port: u16,
        generation: u64,
        now_ms: u64,
        expires_ms: u64,
        physical_ip_mtu: usize,
        seed: u64,
    ) -> Result<Self, Error> {
        let inner_mtu = physical_ip_mtu
            .checked_sub(ESP_HEADROOM)
            .ok_or(Error::Invalid)?;
        if generation == 0
            || generation == u64::MAX
            || pcscf_port == 0
            || expires_ms <= now_ms
            || pcscf.is_unspecified()
            || local.is_unspecified()
            || pcscf.is_multicast()
            || local.is_multicast()
            || local == pcscf
            || local.is_ipv4() != pcscf.is_ipv4()
            || physical_ip_mtu > 1500
        {
            return Err(Error::Invalid);
        }
        let configured = match local {
            IpAddr::V4(a) => config.ipv4.is_some_and(|v| v.0 == a.octets()),
            IpAddr::V6(a) => config.ipv6.is_some_and(|v| v.0 == a.octets()),
        };
        if !configured {
            return Err(Error::Invalid);
        }
        let security = Security::new(generation, now_ms).map_err(signal_error)?;
        let link = protected::Device::new(device, config.medium, security.clone());
        let owner = NetworkOwner::with_mtu(
            link,
            config,
            Epochs {
                application: generation,
                system: generation,
            },
            now_ms,
            seed,
            inner_mtu,
        )
        .map_err(network_error)?;
        Ok(Self {
            network: SharedNetwork::new(owner),
            security,
            local,
            peer: pcscf,
            peer_port: pcscf_port,
            generation,
            expires_ms,
        })
    }
    fn revoke(&self) {
        self.security.revoke();
        let _ = self.network.revoke(
            gen_network::resident::Authority::System,
            self.generation.saturating_add(1),
        );
    }
}
impl<D: NetworkDevice> Drop for Bearer<D> {
    fn drop(&mut self) {
        self.revoke();
    }
}

pub struct HostBackend<
    U: Uicc,
    P: Pdp,
    E: EntropySource,
    M: NetworkMedia<P::Device> = UnavailableMedia,
> {
    media: M,
    calls: calls::Owner,
    sms: sms::Owner,
    profile: Profile,
    uicc: U,
    pdp: P,
    entropy: E,
    epoch: u64,
    now: u64,
    observation: Option<Observation>,
    session: Option<registration::Session<P::Device>>,
    pending: Option<Ticket>,
    events: [Option<Event>; 8],
    read: usize,
    count: usize,
    failure: Option<Error>,
    card_operation: u64,
    revoked: bool,
    recovering: Option<u64>,
}
impl<U: Uicc, P: Pdp, E: EntropySource, M: NetworkMedia<P::Device>> HostBackend<U, P, E, M> {
    pub fn with_media(
        profile: Profile,
        uicc: U,
        pdp: P,
        entropy: E,
        epoch: u64,
        media: M,
    ) -> Result<Self, Error> {
        if epoch == 0 {
            return Err(Error::Invalid);
        }
        Ok(Self {
            media,
            calls: calls::Owner::new(),
            sms: sms::Owner::new(),
            profile,
            uicc,
            pdp,
            entropy,
            epoch,
            now: 0,
            observation: None,
            session: None,
            pending: None,
            events: core::array::from_fn(|_| None),
            read: 0,
            count: 0,
            failure: None,
            card_operation: 0,
            revoked: false,
            recovering: None,
        })
    }
    /// Queues negotiated RFC 4733 media, never a fabricated SIP INFO success.
    pub fn send_dtmf(
        &mut self,
        ticket: Ticket,
        call: gen_telephony::CallId,
        event: u8,
        duration_ms: u16,
    ) -> Result<(), Error> {
        if self.revoked || ticket.modem_epoch != self.epoch {
            return Err(Error::Stale);
        }
        self.calls
            .dtmf(ticket, call, event, duration_ms, &mut self.media, self.now)
    }
    pub fn last_failure(&self) -> Option<Error> {
        self.failure
    }
    fn push(&mut self, event: Event) -> Result<(), Error> {
        if self.count == self.events.len() {
            return Err(Error::Exhausted);
        }
        self.events[(self.read + self.count) % 8] = Some(event);
        self.count += 1;
        Ok(())
    }
    fn pop(&mut self) -> Option<Event> {
        if self.count == 0 {
            return None;
        }
        let event = self.events[self.read].take();
        self.read = (self.read + 1) % 8;
        self.count -= 1;
        event
    }
    fn fail(&mut self, error: Error) {
        self.failure = Some(error);
        self.sms.failed();
        let _ = self.calls.revoke(&mut self.media);
        if let Some(mut s) = self.session.take() {
            s.revoke(&mut self.uicc);
        }
        // Never retain a success/registration event after invalidation.
        self.events.iter_mut().for_each(|e| *e = None);
        self.count = 0;
        self.read = 0;
        if let Some(o) = &self.observation {
            let _ = self.push(Event::Registration {
                subscription: o.card.subscription,
                modem_epoch: self.epoch,
                state: Registration::Offline,
            });
        }
        if let Some(ticket) = self.pending.take() {
            let _ = self.push(Event::Completed {
                ticket,
                result: Err(error),
            });
        }
    }
    fn progress(&mut self) -> Result<(), Error> {
        if self.session.is_none() {
            // Revoked links cannot publish signalling; asynchronous hardware
            // Stop still needs its bounded polling and independent clock.
            let _ = self.media.poll();
        }
        if self.revoked {
            return Ok(());
        }
        if let Some(event) = self.pdp.poll() {
            match event {
                AccessEvent::Ready {
                    ticket,
                    observation,
                    bearer,
                } => {
                    if self.pending != Some(ticket)
                        || ticket.modem_epoch != self.epoch
                        || observation.card.modem_epoch != self.epoch
                        || observation.card.subscription != ticket.subscription
                        || bearer.generation != self.epoch
                        || observation.card.card_epoch == 0
                        || observation.card.channel > 19
                        || observation.identity.stable_sim == [0; 32]
                        || observation.identity.modem_identity == [0; 32]
                    {
                        bearer.revoke();
                        return Ok(());
                    }
                    if observation.sim != SimState::Ready || !observation.radio_enabled {
                        bearer.revoke();
                        return Err(Error::NoService);
                    }
                    if self.session.is_some() {
                        return Err(Error::Busy);
                    }
                    self.media.attach(media::MediaAccess::new(&bearer))?;
                    self.card_operation = self
                        .card_operation
                        .checked_add(1)
                        .filter(|n| *n <= u64::from(u32::MAX))
                        .ok_or(Error::Exhausted)?;
                    self.session = Some(registration::Session::start(
                        &self.profile,
                        bearer,
                        observation.card,
                        (self.card_operation << 32) | 1,
                        &mut self.entropy,
                        self.now,
                    )?);
                    self.push(Event::Sim {
                        subscription: ticket.subscription,
                        modem_epoch: self.epoch,
                        state: observation.sim,
                        pin_remaining: None,
                        puk_remaining: None,
                    })?;
                    self.push(Event::Radio {
                        subscription: ticket.subscription,
                        modem_epoch: self.epoch,
                        enabled: observation.radio_enabled,
                    })?;
                    self.push(Event::Registration {
                        subscription: ticket.subscription,
                        modem_epoch: self.epoch,
                        state: Registration::Searching,
                    })?;
                    self.observation = Some(observation);
                }
                AccessEvent::Completed { ticket, result } => {
                    if self.pending == Some(ticket) {
                        self.pending = None;
                        self.push(Event::Completed { ticket, result })?;
                    }
                }
                AccessEvent::Lost {
                    subscription,
                    modem_epoch,
                } => {
                    if modem_epoch == self.epoch
                        && self
                            .observation
                            .as_ref()
                            .is_some_and(|o| o.card.subscription == subscription)
                    {
                        return Err(Error::NoService);
                    }
                }
            }
        }
        if let Some(session) = &mut self.session
            && let Some(event) =
                session.poll(&self.profile, &mut self.uicc, &mut self.entropy, self.now)?
        {
            match event {
                crate::registration::Event::Registered { .. } => {
                    let o = self.observation.as_ref().ok_or(Error::Stale)?;
                    self.push(Event::Registration {
                        subscription: o.card.subscription,
                        modem_epoch: self.epoch,
                        state: if o.roaming {
                            Registration::Roaming
                        } else {
                            Registration::Home
                        },
                    })?;
                    if let Some(ticket) = self.pending.take() {
                        self.push(Event::Completed {
                            ticket,
                            result: Ok(()),
                        })?;
                    }
                }
                crate::registration::Event::Expired | crate::registration::Event::Deregistered => {
                    return Err(Error::NoService);
                }
                crate::registration::Event::Rejected(_) => return Err(Error::Rejected),
                crate::registration::Event::OutcomeUnknown => {
                    return Err(Error::OutcomeUnknown);
                }
                // A fresh AKA challenge/rekey must precede extension. This
                // owner never pretends a timer has renewed the binding.
                crate::registration::Event::RefreshRequired => return Err(Error::Unsupported),
                _ => {}
            }
        }
        if let Some(session) = &mut self.session
            && let Some(observation) = &self.observation
        {
            self.sms.poll(
                &self.profile,
                session,
                &mut self.entropy,
                self.epoch,
                self.now,
            )?;
            self.calls.poll(
                &self.profile,
                session,
                &mut self.media,
                &mut self.entropy,
                self.now,
            )?;
            if session.has_application()
                && session.queue_free() >= 3
                && self.sms.can_receive()
                && self.calls.can_receive()
            {
                let mut scratch = zeroize::Zeroizing::new([0u8; 8192]);
                let (len, server) = session.take_application(&mut *scratch)?;
                let message =
                    crate::sip::Message::datagram(&scratch[..len]).map_err(signal_error)?;
                if message.cseq().map_err(signal_error)?.1 == crate::sip::Method::Message {
                    self.sms.receive(
                        &message,
                        server,
                        &self.profile,
                        observation.card.subscription,
                        self.epoch,
                        session,
                        self.now,
                    )?;
                } else {
                    self.calls.receive(
                        &message,
                        server,
                        &self.profile,
                        observation.card.subscription,
                        self.epoch,
                        session,
                        &mut self.media,
                        &mut self.entropy,
                        self.now,
                    )?;
                }
            }
        }
        Ok(())
    }
}
impl<U: Uicc, P: Pdp, E: EntropySource, M: NetworkMedia<P::Device>> Backend
    for HostBackend<U, P, E, M>
{
    fn submit(&mut self, command: Command) -> Result<(), Error> {
        if self.revoked || self.epoch == 0 {
            return Err(Error::Unavailable);
        }
        if command.ticket.modem_epoch != self.epoch {
            return Err(Error::Stale);
        }
        if self
            .observation
            .as_ref()
            .is_some_and(|o| o.card.subscription != command.ticket.subscription)
        {
            return Err(Error::Stale);
        }
        if matches!(command.kind, CommandKind::SetRadio(false)) {
            self.fail(Error::Forbidden);
            let ticket = command.ticket;
            self.pdp.submit(command)?;
            self.pending = Some(ticket);
            return Ok(());
        }
        if self.pending.is_some() {
            return Err(Error::Busy);
        }
        if matches!(command.kind, CommandKind::Query) && self.session.is_some() {
            if self.count > 5 {
                return Err(Error::Busy);
            }
            let o = self.observation.as_ref().ok_or(Error::Unavailable)?;
            if o.card.subscription != command.ticket.subscription {
                return Err(Error::Stale);
            }
            let active = self
                .session
                .as_ref()
                .and_then(|s| s.registered_until())
                .is_some_and(|t| self.now < t);
            let state = if active {
                if o.roaming {
                    Registration::Roaming
                } else {
                    Registration::Home
                }
            } else {
                Registration::Searching
            };
            self.push(Event::Registration {
                subscription: command.ticket.subscription,
                modem_epoch: self.epoch,
                state,
            })?;
            self.push(Event::Completed {
                ticket: command.ticket,
                result: Ok(()),
            })?;
            return Ok(());
        }
        if let CommandKind::SendSms { ref tpdu, .. } = command.kind {
            let session = self.session.as_mut().ok_or(Error::NoService)?;
            return self.sms.send(
                command.ticket,
                tpdu.as_bytes(),
                &self.profile,
                session,
                &mut self.entropy,
                self.now,
            );
        }
        if !matches!(command.kind, CommandKind::Query | CommandKind::SetRadio(_)) {
            if !calls::Owner::supported(self.media.capabilities(), self.profile.transport) {
                return Err(Error::Unsupported);
            }
            let session = self.session.as_mut().ok_or(Error::NoService)?;
            return self.calls.submit(
                command,
                &self.profile,
                session,
                &mut self.media,
                &mut self.entropy,
                self.now,
            );
        }
        if self.session.is_some() {
            return Err(Error::Busy);
        }
        let ticket = command.ticket;
        self.pdp.submit(command)?;
        self.pending = Some(ticket);
        Ok(())
    }
    fn poll(&mut self) -> Option<Event> {
        if let Err(error) = self.progress() {
            self.fail(error);
        }
        if let Some(event) = self.sms.pop() {
            return Some(event);
        }
        if let Some(event) = self.calls.pop() {
            return Some(event);
        }
        self.pop()
    }
    fn revoke(&mut self, modem_epoch: u64) -> Result<(), Error> {
        self.fail(Error::Forbidden);
        self.sms.clear();
        self.events.iter_mut().for_each(|e| *e = None);
        self.count = 0;
        self.observation = None;
        self.pending = None;
        self.revoked = true;
        self.recovering = None;
        let card = self.uicc.revoke(modem_epoch);
        let bearer = self.pdp.revoke(modem_epoch);
        card.and(bearer)
    }
    fn bind_call(&mut self, call: gen_telephony::CallId, network_id: u32) {
        self.calls.bind(call, network_id);
    }
    fn requires_reinitialize(&self) -> bool {
        self.revoked
    }
    fn begin_reinitialize(&mut self, epoch: u64) -> Result<(), Error> {
        if epoch <= self.epoch || !self.revoked || self.recovering.is_some() {
            return Err(Error::Stale);
        }
        self.pdp.begin_reinitialize(epoch)?;
        self.recovering = Some(epoch);
        Ok(())
    }
    fn poll_reinitialize(&mut self) -> Result<bool, Error> {
        let epoch = self.recovering.ok_or(Error::Stale)?;
        if !self.pdp.poll_reinitialize()? {
            return Ok(false);
        }
        self.epoch = epoch;
        self.revoked = false;
        self.recovering = None;
        self.failure = None;
        Ok(true)
    }
    fn bind_subscription(
        &mut self,
        kind: gen_telephony::SimKind,
        id: SubscriptionId,
        epoch: u64,
    ) -> Result<(), Error> {
        if self.revoked || epoch != self.epoch {
            return Err(Error::Stale);
        }
        self.pdp.bind_subscription(kind, id, epoch)
    }
    fn set_time(&mut self, now_micros: u64) {
        let now = now_micros / 1000;
        if now < self.now {
            self.fail(Error::Stale);
            self.epoch = 0;
            self.revoked = true;
            return;
        }
        self.now = now;
        self.pdp.set_time(now);
        if let Some(session) = self.session.as_mut()
            && let Err(error) = session.set_time(now)
        {
            self.fail(error);
        }
    }
    fn next_deadline(&self) -> Option<u64> {
        self.pdp
            .next_deadline_ms()
            .into_iter()
            .chain(self.session.as_ref().and_then(|s| s.deadline()))
            .chain(self.calls.deadline())
            .chain(self.sms.deadline())
            .chain(self.media.next_deadline_ms())
            .min()
            .and_then(|n| n.checked_mul(1000))
    }
    fn set_private_reception(&mut self, allowed: bool) {
        self.sms.enabled(allowed);
    }
    fn set_wap_reception(&mut self, allowed: bool) {
        self.sms.wap(allowed);
    }
    fn poll_received(&mut self) -> Option<gen_telephony::inbox::ReceivedSms> {
        self.sms.received()
    }
    fn poll_delivery_report(&mut self) -> Option<gen_telephony::inbox::ReceivedReport> {
        self.sms.report()
    }
    fn poll_wap_push(&mut self) -> Option<gen_telephony::inbox::ReceivedWap> {
        self.sms.wap_push()
    }
    fn acknowledge_received(
        &mut self,
        token: gen_telephony::inbox::ReceiptToken,
    ) -> Result<(), Error> {
        self.sms.acknowledge(token)
    }
    fn subscription_identity(
        &self,
        subscription: SubscriptionId,
    ) -> Option<gen_telephony::SubscriptionIdentity> {
        let o = self
            .observation
            .as_ref()
            .filter(|o| o.card.subscription == subscription)?;
        Some(gen_telephony::SubscriptionIdentity {
            stable_sim: o.identity.stable_sim,
            modem_identity: o.identity.modem_identity,
        })
    }
    fn discover_subscriptions(&mut self) -> Result<[Option<SubscriptionDescriptor>; 4], Error> {
        if self.revoked {
            return Err(Error::Unavailable);
        }
        let kind = self.pdp.observed_kind()?;
        Ok([
            Some(SubscriptionDescriptor {
                kind,
                capabilities: Capabilities {
                    voice: calls::Owner::supported(
                        self.media.capabilities(),
                        self.profile.transport,
                    ),
                    sms: self.profile.sms.is_some(),
                    hold: calls::Owner::supported(
                        self.media.capabilities(),
                        self.profile.transport,
                    ),
                    ims: true,
                    emergency: false,
                },
            }),
            None,
            None,
            None,
        ])
    }
}
impl<U: Uicc, P: Pdp, E: EntropySource, M: NetworkMedia<P::Device>> Drop
    for HostBackend<U, P, E, M>
{
    fn drop(&mut self) {
        let _ = self.revoke(self.epoch);
    }
}
fn signal_error(e: SignalError) -> Error {
    match e {
        SignalError::Capacity => Error::Exhausted,
        SignalError::Unsupported => Error::Unsupported,
        SignalError::Stale | SignalError::ClockRollback => Error::Stale,
        SignalError::Expired => Error::Timeout,
        _ => Error::Rejected,
    }
}
fn network_error(e: gen_network::resident::Error) -> Error {
    use gen_network::resident::Error as N;
    match e {
        N::Capacity | N::Busy => Error::Busy,
        N::Revoked | N::Clock => Error::Stale,
        N::Configuration | N::TooLarge | N::BufferTooSmall => Error::Invalid,
        N::Device | N::Closed => Error::Unavailable,
    }
}

impl<U: Uicc, P: Pdp, E: EntropySource> HostBackend<U, P, E, UnavailableMedia> {
    pub fn new(profile: Profile, uicc: U, pdp: P, entropy: E, epoch: u64) -> Result<Self, Error> {
        Self::with_media(profile, uicc, pdp, entropy, epoch, UnavailableMedia)
    }
}
