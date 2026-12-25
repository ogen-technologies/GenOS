//! RTP transport on the same resident PDP owner. A local reservation admits no
//! peer traffic. Only a negotiated peer + payload binding installs a media
//! selector; a failed ESP packet is never reclassified as clear RTP.
use super::{Bearer, contracts::MediaFormat};
use crate::link::{MediaRoute, Security};
use alloc::rc::Rc;
use core::{cell::Cell, net::IpAddr};
use gen_hal::{audio::Failure, services::NetworkDevice};
use gen_media::voice::{PeerBinding, Transport};
use gen_network::{
    protected,
    resident::{Address, Authority, Channel, Endpoint, SharedNetwork},
};
use gen_telephony::Error;

pub struct MediaAccess<D: NetworkDevice> {
    network: SharedNetwork<protected::Device<D, Security>>,
    security: Security,
    local: IpAddr,
    expires: u64,
    generation: u64,
}
impl<D: NetworkDevice> MediaAccess<D> {
    pub(super) fn new(bearer: &Bearer<D>) -> Self {
        Self {
            network: bearer.network.clone(),
            security: bearer.security.clone(),
            local: bearer.local,
            expires: bearer.expires_ms,
            generation: bearer.generation,
        }
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn local_address(&self) -> Address {
        address(self.local)
    }
    pub fn now_us(&self) -> Result<u64, Error> {
        self.security
            .now()
            .map_err(super::signal_error)?
            .checked_mul(1000)
            .ok_or(Error::Invalid)
    }
    pub fn reserve(
        &self,
        port: u16,
        format: MediaFormat,
        events: Option<u8>,
    ) -> Result<RtpTransport<D>, Error> {
        if format.payload > 127 || events.is_some_and(|p| p > 127 || p == format.payload) {
            return Err(Error::Invalid);
        }
        let now = self.security.now().map_err(super::signal_error)?;
        let channel = self
            .network
            .reserve_datagram(
                Authority::System,
                port,
                address(self.local),
                Some(self.expires),
                now,
            )
            .map_err(super::network_error)?;
        Ok(RtpTransport {
            network: self.network.clone(),
            security: self.security.clone(),
            local: Endpoint {
                address: address(self.local),
                port,
            },
            channel: Some(channel),
            peer: None,
            expires: self.expires,
            format,
            events,
            live: Rc::new(Cell::new(false)),
            bound: false,
        })
    }
}
pub struct RtpTransport<D: NetworkDevice> {
    network: SharedNetwork<protected::Device<D, Security>>,
    security: Security,
    local: Endpoint,
    channel: Option<Channel>,
    peer: Option<Endpoint>,
    expires: u64,
    format: MediaFormat,
    events: Option<u8>,
    live: Rc<Cell<bool>>,
    bound: bool,
}
impl<D: NetworkDevice> RtpTransport<D> {
    pub fn local_endpoint(&self) -> Endpoint {
        self.local
    }
    pub fn peer_endpoint(&self) -> Option<Endpoint> {
        self.peer
    }
    fn now(&self) -> Result<u64, Failure> {
        let now = self.security.now().map_err(|_| Failure::Unavailable)?;
        if self
            .security
            .registered_until()
            .is_none_or(|end| now >= end)
        {
            return Err(Failure::Unavailable);
        }
        Ok(now)
    }
    fn ready(&self) -> Result<Channel, Failure> {
        if !self.bound || !self.live.get() {
            return Err(Failure::Unavailable);
        }
        self.channel.ok_or(Failure::Unavailable)
    }
}
impl<D: NetworkDevice> PeerBinding for RtpTransport<D> {
    type Peer = Endpoint;
    fn bind_peer(&mut self, peer: Endpoint) -> Result<(), Failure> {
        if self.bound || self.channel.is_none() {
            return Err(Failure::Invalid);
        }
        let now = self.now()?;
        let channel = self.channel.ok_or(Failure::Unavailable)?;
        self.network
            .bind_datagram_peer(channel, peer, now)
            .map_err(network_error)?;
        self.live.set(true);
        let result = self.security.admit_media(MediaRoute {
            local: ip(self.local.address),
            peer: ip(peer.address),
            local_port: self.local.port,
            peer_port: peer.port,
            payload: self.format.payload,
            events: self.events,
            expires: self.expires,
            live: self.live.clone(),
        });
        if result.is_err() {
            self.revoke();
            return Err(Failure::Unavailable);
        }
        self.bound = true;
        self.peer = Some(peer);
        Ok(())
    }
}
impl<D: NetworkDevice> Transport for RtpTransport<D> {
    fn send(&mut self, packet: &[u8]) -> Result<(), Failure> {
        let channel = self.ready()?;
        let now = self.now()?;
        let rtp = gen_media::rtp::Packet::parse(packet).map_err(|_| Failure::Invalid)?;
        if rtp.header.payload_type != self.format.payload
            && Some(rtp.header.payload_type) != self.events
        {
            return Err(Failure::Invalid);
        }
        self.network
            .send_datagram(channel, packet, now)
            .map_err(network_error)
    }
    fn receive(&mut self, out: &mut [u8]) -> Result<Option<usize>, Failure> {
        let channel = self.ready()?;
        let now = self.now()?;
        self.network
            .receive_datagram(channel, out, now)
            .map_err(network_error)
    }
    fn discard(&mut self) {
        if let Some(c) = self.channel {
            let _ = self.network.discard_datagram(c);
        }
    }
    fn revoke(&mut self) {
        self.live.set(false);
        if let Some(c) = self.channel.take() {
            let _ = self.network.close_datagram(c);
        }
        self.peer = None;
    }
}
impl<D: NetworkDevice> Drop for RtpTransport<D> {
    fn drop(&mut self) {
        self.revoke();
    }
}
fn network_error(e: gen_network::resident::Error) -> Failure {
    use gen_network::resident::Error as N;
    match e {
        N::Busy | N::Capacity => Failure::Busy,
        N::Configuration | N::TooLarge | N::BufferTooSmall => Failure::Invalid,
        _ => Failure::Unavailable,
    }
}
fn address(a: IpAddr) -> Address {
    match a {
        IpAddr::V4(v) => Address::V4(v.octets()),
        IpAddr::V6(v) => Address::V6(v.octets()),
    }
}
fn ip(a: Address) -> IpAddr {
    match a {
        Address::V4(v) => IpAddr::V4(v.into()),
        Address::V6(v) => IpAddr::V6(v.into()),
    }
}
