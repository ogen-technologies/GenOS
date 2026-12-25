//! Shared IMS registration/security owner used by the actual IP/ESP link.
//! This Rc handle is deliberately confined to one supervisor context. Protocol
//! methods end their checked borrow before any network progression or await.
use crate::{
    Error,
    digest::Authorization,
    registration::{self, Owner},
    security::Access,
    sip::{Message, Method, StartLine, Transport},
    transaction::Key,
};
use alloc::rc::Rc;
use core::{
    cell::{Cell, RefCell},
    net::IpAddr,
};
use gen_network::protected::{Action, Error as PacketError, Packet, Protection};

/// AES-GCM ESP transport overhead is at most 37 bytes; reserve a rounded 40.
/// Configure NetworkOwner::with_mtu with physical IP MTU minus this value.
pub const ESP_HEADROOM: usize = 40;
pub struct Bootstrap {
    pub local: IpAddr,
    pub peer: IpAddr,
    pub local_port: u16,
    pub peer_port: u16,
    pub key: Key,
    pub expires_ms: u64,
}
/// Explicit RTP/AVP bearer admission, independent of SIP ESP. This is never
/// selected as a fallback for an ESP failure. The modem/PDP must already own
/// the media bearer protection; this API does not manufacture SRTP keys.
pub(crate) struct MediaRoute {
    pub local: IpAddr,
    pub peer: IpAddr,
    pub local_port: u16,
    pub peer_port: u16,
    pub payload: u8,
    pub events: Option<u8>,
    pub expires: u64,
    pub live: Rc<Cell<bool>>,
}
struct State {
    owner: Owner,
    generation: u64,
    now: u64,
    bootstrap: Option<Bootstrap>,
    draining: bool,
    media: [Option<MediaRoute>; 2],
}
pub struct Security(Rc<RefCell<State>>, Rc<Cell<bool>>);
impl Clone for Security {
    fn clone(&self) -> Self {
        Self(self.0.clone(), self.1.clone())
    }
}
impl Security {
    pub fn new(generation: u64, now: u64) -> Result<Self, Error> {
        Ok(Self(
            Rc::new(RefCell::new(State {
                owner: Owner::new(generation, now)?,
                generation,
                now,
                bootstrap: None,
                draining: false,
                media: core::array::from_fn(|_| None),
            })),
            Rc::new(Cell::new(false)),
        ))
    }
    pub fn set_time(&self, generation: u64, now: u64) -> Result<(), Error> {
        if self.1.get() {
            return Err(Error::Stale);
        }
        let mut s = self.0.try_borrow_mut().map_err(|_| Error::Capacity)?;
        if generation != s.generation || generation == 0 {
            return Err(Error::Stale);
        }
        if now < s.now {
            s.owner.revoke();
            s.generation = 0;
            s.bootstrap = None;
            return Err(Error::ClockRollback);
        }
        s.now = now;
        if s.bootstrap.as_ref().is_some_and(|b| now >= b.expires_ms) {
            s.bootstrap = None;
        }
        Ok(())
    }
    pub(crate) fn now(&self) -> Result<u64, Error> {
        if self.1.get() {
            return Err(Error::Stale);
        }
        let s = self.0.try_borrow().map_err(|_| Error::Capacity)?;
        if s.generation == 0 {
            return Err(Error::Stale);
        }
        Ok(s.now)
    }
    pub(crate) fn admit_media(&self, route: MediaRoute) -> Result<(), Error> {
        if self.1.get() {
            return Err(Error::Stale);
        }
        let mut s = self.0.try_borrow_mut().map_err(|_| Error::Capacity)?;
        if s.owner.expires_at().is_none_or(|t| s.now >= t) || route.expires <= s.now {
            return Err(Error::Expired);
        }
        if route.local_port == 0
            || route.peer_port == 0
            || route.payload > 127
            || route.events.is_some_and(|p| p > 127 || p == route.payload)
            || route.local.is_unspecified()
            || route.peer.is_unspecified()
            || route.local.is_multicast()
            || route.peer.is_multicast()
            || route.local.is_ipv4() != route.peer.is_ipv4()
        {
            return Err(Error::Syntax);
        }
        for slot in &mut s.media {
            if slot.as_ref().is_some_and(|r| !r.live.get()) {
                *slot = None;
            }
        }
        if s.media
            .iter()
            .flatten()
            .any(|r| r.local == route.local && r.local_port == route.local_port)
        {
            return Err(Error::Duplicate);
        }
        let slot = s
            .media
            .iter_mut()
            .find(|r| r.is_none())
            .ok_or(Error::Capacity)?;
        *slot = Some(route);
        Ok(())
    }
    pub fn bootstrap(&self, permit: Bootstrap) -> Result<(), Error> {
        if self.1.get() {
            return Err(Error::Stale);
        }
        let mut s = self.0.try_borrow_mut().map_err(|_| Error::Capacity)?;
        if permit.expires_ms <= s.now
            || permit.expires_ms - s.now > 32_000
            || permit.local_port == 0
            || permit.peer_port == 0
            || permit.local == permit.peer
            || permit.local.is_unspecified()
            || permit.peer.is_unspecified()
            || permit.local.is_multicast()
            || permit.peer.is_multicast()
            || permit.local.is_ipv4() != permit.peer.is_ipv4()
            || permit.key.method != Method::Register
        {
            return Err(Error::Syntax);
        }
        if s.owner.expires_at().is_some() || s.owner.access().active_ticket().is_some() {
            return Err(Error::Stale);
        }
        s.bootstrap = Some(permit);
        s.draining = false;
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    pub fn registration_sent(
        &self,
        access: Access,
        authorization: Authorization,
        key: Key,
        contact: &str,
        expires: u32,
        transport: Transport,
    ) -> Result<(), Error> {
        if self.1.get() {
            return Err(Error::Stale);
        }
        let mut s = self.0.try_borrow_mut().map_err(|_| Error::Capacity)?;
        let (generation, now) = (s.generation, s.now);
        s.owner.sent(
            generation,
            now,
            access,
            authorization,
            key,
            contact,
            expires,
            transport,
        )?;
        if let Some(permit) = &mut s.bootstrap {
            permit.expires_ms = permit.expires_ms.min(now.saturating_add(5000));
        }
        s.draining = true;
        Ok(())
    }
    pub fn registration_response(
        &self,
        message: &Message<'_>,
    ) -> Result<registration::Event, Error> {
        if self.1.get() {
            return Err(Error::Stale);
        }
        let mut s = self.0.try_borrow_mut().map_err(|_| Error::Capacity)?;
        let (g, n) = (s.generation, s.now);
        s.owner.response(g, n, message)
    }
    pub fn poll_registration(&self) -> Result<registration::Event, Error> {
        if self.1.get() {
            return Err(Error::Stale);
        }
        let mut s = self.0.try_borrow_mut().map_err(|_| Error::Capacity)?;
        let (g, n) = (s.generation, s.now);
        s.owner.poll(g, n)
    }
    pub fn deadline(&self) -> Option<u64> {
        let s = self.0.try_borrow().ok()?;
        s.owner
            .deadline()
            .into_iter()
            .chain(s.bootstrap.as_ref().map(|b| b.expires_ms))
            .min()
    }
    /// Encoded Route headers copied under a short checked borrow. No callback
    /// or network progression is executed while the security owner is borrowed.
    pub fn service_routes(&self, out: &mut [u8]) -> Result<usize, Error> {
        use core::fmt::Write;
        if self.1.get() {
            return Err(Error::Stale);
        }
        let s = self.0.try_borrow().map_err(|_| Error::Capacity)?;
        let mut text = crate::dialog::Text::<4096>::empty();
        for route in s.owner.service_routes() {
            write!(text, "Route: <{route}>\r\n").map_err(|_| Error::Capacity)?;
        }
        let data = text.as_str().as_bytes();
        let dest = out.get_mut(..data.len()).ok_or(Error::Capacity)?;
        dest.copy_from_slice(data);
        Ok(data.len())
    }
    pub fn registered_until(&self) -> Option<u64> {
        if self.1.get() {
            return None;
        }
        self.0.try_borrow().ok()?.owner.expires_at()
    }
    pub fn revoke(&self) {
        // Logical revocation precedes any fallible checked borrow. A nested
        // caller cannot retain permission because erasure is momentarily busy.
        self.1.set(true);
        if let Ok(mut s) = self.0.try_borrow_mut() {
            for route in s.media.iter().flatten() {
                route.live.set(false);
            }
            s.media = core::array::from_fn(|_| None);
            s.owner.revoke();
            s.bootstrap = None;
            s.generation = 0;
        }
    }
}
impl Protection for Security {
    fn outbound(&mut self, packet: Packet<'_>, output: &mut [u8]) -> Result<Action, PacketError> {
        let mut s = self
            .0
            .try_borrow_mut()
            .map_err(|_| PacketError::Unavailable)?;
        if self.1.get() || s.generation == 0 {
            return Err(PacketError::Denied);
        }
        if neighbor(&packet) {
            return Ok(Action::Pass);
        }
        if media_packet(&s, &packet, false) {
            return Ok(Action::Pass);
        }
        if bootstrap_packet(&s, &packet, false)? {
            return Ok(Action::Pass);
        }
        let (g, n) = (s.generation, s.now);
        let length = s
            .owner
            .access()
            .seal_packet(
                g,
                n,
                packet.source,
                packet.destination,
                packet.protocol,
                packet.payload,
                output,
            )
            .map_err(|_| PacketError::Denied)?;
        Ok(Action::Replace {
            protocol: 50,
            length,
        })
    }
    fn inbound(&mut self, packet: Packet<'_>, output: &mut [u8]) -> Result<Action, PacketError> {
        let mut s = self
            .0
            .try_borrow_mut()
            .map_err(|_| PacketError::Unavailable)?;
        if self.1.get() || s.generation == 0 {
            return Err(PacketError::Denied);
        }
        if neighbor(&packet) {
            return Ok(Action::Pass);
        }
        if packet.protocol != 50 {
            return if media_packet(&s, &packet, true) || bootstrap_packet(&s, &packet, true)? {
                Ok(Action::Pass)
            } else {
                Err(PacketError::Denied)
            };
        }
        let (g, n) = (s.generation, s.now);
        let opened = s
            .owner
            .access()
            .open(
                g,
                n,
                packet.source,
                packet.destination,
                packet.payload,
                output,
            )
            .map_err(|_| PacketError::Denied)?;
        Ok(Action::Replace {
            protocol: opened.protocol,
            length: opened.payload.len(),
        })
    }
}
fn neighbor(packet: &Packet<'_>) -> bool {
    packet.protocol == 58
        && packet.source.is_ipv6()
        && packet.destination.is_ipv6()
        && matches!(packet.payload.first(), Some(135 | 136))
        && packet.payload.len() >= 24
}
fn bootstrap_packet(s: &State, p: &Packet<'_>, incoming: bool) -> Result<bool, PacketError> {
    let Some(b) = s.bootstrap.as_ref().filter(|b| s.now < b.expires_ms) else {
        return Ok(false);
    };
    let (source, destination, sport, dport) = if incoming {
        (b.peer, b.local, b.peer_port, b.local_port)
    } else {
        (b.local, b.peer, b.local_port, b.peer_port)
    };
    if p.source != source
        || p.destination != destination
        || !matches!(p.protocol, 6 | 17)
        || p.payload.len() < 8
    {
        return Ok(false);
    }
    if u16::from_be_bytes([p.payload[0], p.payload[1]]) != sport
        || u16::from_be_bytes([p.payload[2], p.payload[3]]) != dport
    {
        return Ok(false);
    }
    if p.protocol == 6 {
        if p.payload.len() < 20 {
            return Err(PacketError::Malformed);
        }
        let header = usize::from(p.payload[12] >> 4) * 4;
        if header < 20 || header > p.payload.len() {
            return Err(PacketError::Malformed);
        }
        // TCP segmentation is framed by the service SIP decoder, not a packet hook.
        // After protection starts only empty ACK/FIN/RST for old TCP teardown pass.
        return Ok(!s.draining || header == p.payload.len() && p.payload[13] & 0x02 == 0);
    }
    if s.draining {
        return Ok(false);
    }
    if usize::from(u16::from_be_bytes([p.payload[4], p.payload[5]])) != p.payload.len() {
        return Err(PacketError::Malformed);
    }
    let message = Message::datagram(&p.payload[8..]).map_err(|_| PacketError::Denied)?;
    if !b.key.matches(&message).map_err(|_| PacketError::Denied)? {
        return Ok(false);
    }
    Ok(if incoming {
        matches!(
            message.start,
            StartLine::Response {
                status: 100..=199 | 401,
                ..
            }
        )
    } else {
        matches!(
            message.start,
            StartLine::Request {
                method: Method::Register,
                ..
            }
        )
    })
}

fn media_packet(s: &State, p: &Packet<'_>, incoming: bool) -> bool {
    if p.protocol != 17 || p.payload.len() < 20 || s.owner.expires_at().is_none_or(|t| s.now >= t) {
        return false;
    }
    if usize::from(u16::from_be_bytes([p.payload[4], p.payload[5]])) != p.payload.len() {
        return false;
    }
    let Ok(rtp) = gen_media::rtp::Packet::parse(&p.payload[8..]) else {
        return false;
    };
    s.media.iter().flatten().any(|r| {
        if !r.live.get()
            || s.now >= r.expires
            || rtp.header.payload_type != r.payload && Some(rtp.header.payload_type) != r.events
        {
            return false;
        }
        let (source, dest, src, dst) = if incoming {
            (r.peer, r.local, r.peer_port, r.local_port)
        } else {
            (r.local, r.peer, r.local_port, r.peer_port)
        };
        p.source == source
            && p.destination == dest
            && u16::from_be_bytes([p.payload[0], p.payload[1]]) == src
            && u16::from_be_bytes([p.payload[2], p.payload[3]]) == dst
    })
}
