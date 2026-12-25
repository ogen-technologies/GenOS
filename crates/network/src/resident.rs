//! Resident, bounded UDP/TCP owner. One instance exclusively owns one network link.
//!
//! The supervisor supplies admitted application/system epochs. This API is not
//! an application permission broker. The two authorities revoke independently;
//! locking presentation must not accidentally kill an admitted IMS session.
//! Sockets and payload buffers are allocated once at construction. The narrow
//! smoltcp erasure extension clears consumed and queued bytes at revocation.
use alloc::{rc::Rc, vec, vec::Vec};
use core::cell::RefCell;
use gen_hal::services::NetworkDevice;
use smoltcp::{
    iface::{Config, Interface, PollIngressSingleResult, SocketHandle, SocketSet},
    phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken},
    socket::{tcp, udp},
    time::Instant,
    wire::{EthernetAddress, HardwareAddress, IpAddress, IpCidr, IpEndpoint, IpListenEndpoint},
};
use zeroize::Zeroize;

pub const CHANNELS: usize = 8;
pub const STREAMS: usize = 4;
pub const STREAM_BYTES: usize = 16 * 1024;
pub const DATAGRAM_BYTES: usize = 1232;
pub const QUEUE_DEPTH: usize = 2;
pub const PACKETS_PER_POLL: usize = 8;
const FRAME_BYTES: usize = 1514;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Address {
    V4([u8; 4]),
    V6([u8; 16]),
}
impl Address {
    fn ip(self) -> IpAddress {
        match self {
            Self::V4(bytes) => IpAddress::Ipv4(bytes.into()),
            Self::V6(bytes) => IpAddress::Ipv6(bytes.into()),
        }
    }
    fn specified_unicast(self) -> bool {
        let ip = self.ip();
        !ip.is_unspecified()
            && !ip.is_multicast()
            && !matches!(self, Self::V4([255, 255, 255, 255]))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Endpoint {
    pub address: Address,
    pub port: u16,
}
impl Endpoint {
    fn ip(self) -> IpEndpoint {
        IpEndpoint::new(self.address.ip(), self.port)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinkMedium {
    Ethernet,
    Ip,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Configuration {
    pub medium: LinkMedium,
    pub ipv4: Option<([u8; 4], u8)>,
    pub ipv6: Option<([u8; 16], u8)>,
    pub gateway4: Option<[u8; 4]>,
    pub gateway6: Option<[u8; 16]>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Authority {
    Application,
    System,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Epochs {
    pub application: u64,
    pub system: u64,
}
impl Epochs {
    fn get(self, authority: Authority) -> u64 {
        match authority {
            Authority::Application => self.application,
            Authority::System => self.system,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Channel {
    slot: u8,
    serial: u64,
    epoch: u64,
    authority: Authority,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Configuration,
    Revoked,
    Capacity,
    TooLarge,
    BufferTooSmall,
    Clock,
    Device,
    Closed,
    Busy,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Progress {
    pub received: usize,
    pub submitted: usize,
    pub discarded: usize,
    pub next_poll_ms: Option<u64>,
}

struct Packet {
    bytes: [u8; DATAGRAM_BYTES],
    len: usize,
}
impl Packet {
    const fn empty() -> Self {
        Self {
            bytes: [0; DATAGRAM_BYTES],
            len: 0,
        }
    }
    fn clear(&mut self) {
        self.bytes.zeroize();
        self.len = 0;
    }
}
struct Queue {
    packets: [Packet; QUEUE_DEPTH],
    first: usize,
    len: usize,
}
impl Queue {
    const fn empty() -> Self {
        Self {
            packets: [const { Packet::empty() }; QUEUE_DEPTH],
            first: 0,
            len: 0,
        }
    }
    fn push(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if bytes.len() > DATAGRAM_BYTES {
            return Err(Error::TooLarge);
        }
        if self.len == QUEUE_DEPTH {
            return Err(Error::Capacity);
        }
        let packet = &mut self.packets[(self.first + self.len) % QUEUE_DEPTH];
        packet.bytes[..bytes.len()].copy_from_slice(bytes);
        packet.len = bytes.len();
        self.len += 1;
        Ok(())
    }
    fn peek(&self) -> Option<&[u8]> {
        (self.len != 0).then(|| {
            let p = &self.packets[self.first];
            &p.bytes[..p.len]
        })
    }
    fn pop(&mut self) {
        if self.len != 0 {
            self.packets[self.first].clear();
            self.first = (self.first + 1) % QUEUE_DEPTH;
            self.len -= 1;
        }
    }
    fn clear(&mut self) {
        for p in &mut self.packets {
            p.clear();
        }
        self.len = 0;
        self.first = 0;
    }
}

#[derive(Clone, Copy)]
struct Admission {
    handle: Channel,
    local: IpListenEndpoint,
    peer: Option<Endpoint>,
    expires: Option<u64>,
}
struct Slot {
    admission: Option<Admission>,
    rx: Queue,
    tx: Queue,
}
impl Slot {
    const fn empty() -> Self {
        Self {
            admission: None,
            rx: Queue::empty(),
            tx: Queue::empty(),
        }
    }
    fn clear(&mut self) {
        self.admission = None;
        self.rx.clear();
        self.tx.clear();
    }
}
/// A TCP handle is tied to this owner, admission epoch and a non-reused serial.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StreamChannel {
    slot: u8,
    serial: u64,
    epoch: u64,
    authority: Authority,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StreamState {
    Connecting,
    Established,
    PeerClosed,
    Closed,
}
#[derive(Clone, Copy)]
struct StreamAdmission {
    handle: StreamChannel,
    expires: u64,
    local_port: u16,
    peer: Endpoint,
}

/// One exclusive link owner. Allocates all sockets once; progression is bounded.
pub struct NetworkOwner<D: NetworkDevice> {
    device: Transport<D>,
    interface: Interface,
    config: Configuration,
    epochs: Epochs,
    slots: [Slot; CHANNELS],
    streams: [Option<StreamAdmission>; STREAMS],
    sockets: SocketSet<'static>,
    datagram_handles: [SocketHandle; CHANNELS],
    stream_handles: [SocketHandle; STREAMS],
    serial: u64,
    now: u64,
    last_shared_poll: Option<u64>,
    interrupt_source: fn() -> Option<u64>,
    harvested_interrupt: Option<u64>,
    next_poll: Option<u64>,
    faulted: bool,
}
/// Compatibility name; UDP and TCP use the very same interface and driver.
pub type DatagramOwner<D> = NetworkOwner<D>;

/// Supervisor CPU0 handle. No reference into the owner survives a callback or
/// await, and this Rc-backed type cannot cross CPUs. Clone allocates nothing.
pub struct SharedNetwork<D: NetworkDevice>(Rc<RefCell<NetworkOwner<D>>>);
impl<D: NetworkDevice> Clone for SharedNetwork<D> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
impl<D: NetworkDevice> SharedNetwork<D> {
    pub fn new(owner: NetworkOwner<D>) -> Self {
        Self(Rc::new(RefCell::new(owner)))
    }
    pub(crate) fn with<R>(
        &self,
        f: impl FnOnce(&mut NetworkOwner<D>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let mut owner = self.0.try_borrow_mut().map_err(|_| Error::Busy)?;
        f(&mut owner)
    }
    /// Futures on this shared owner spend at most one eight-packet slice per
    /// millisecond together. Cloning a connection cannot multiply that budget.
    pub fn poll(&self, now_ms: u64) -> Result<Progress, Error> {
        self.with(|o| {
            o.advance(now_ms)?;
            if o.last_shared_poll == Some(now_ms) {
                return Ok(Progress {
                    next_poll_ms: o.next_deadline_ms(),
                    ..Progress::default()
                });
            }
            o.poll(now_ms)
        })
    }
    pub fn open_datagram(
        &self,
        authority: Authority,
        local_port: u16,
        peer: Endpoint,
        expires_ms: Option<u64>,
        now_ms: u64,
    ) -> Result<Channel, Error> {
        self.with(|o| o.open(authority, local_port, peer, expires_ms, now_ms))
    }
    pub fn reserve_datagram(
        &self,
        authority: Authority,
        local_port: u16,
        local: Address,
        expires: Option<u64>,
        now: u64,
    ) -> Result<Channel, Error> {
        self.with(|o| o.reserve(authority, local_port, local, expires, now))
    }
    pub fn bind_datagram_peer(
        &self,
        channel: Channel,
        peer: Endpoint,
        now: u64,
    ) -> Result<(), Error> {
        self.with(|o| o.bind_peer(channel, peer, now))
    }
    pub fn send_datagram(&self, channel: Channel, data: &[u8], now_ms: u64) -> Result<(), Error> {
        self.with(|o| o.send(channel, data, now_ms))
    }
    pub fn receive_datagram(
        &self,
        channel: Channel,
        out: &mut [u8],
        now_ms: u64,
    ) -> Result<Option<usize>, Error> {
        self.with(|o| o.receive(channel, out, now_ms))
    }
    pub fn discard_datagram(&self, channel: Channel) -> Result<(), Error> {
        self.with(|o| o.discard(channel))
    }
    pub fn close_datagram(&self, channel: Channel) -> Result<(), Error> {
        self.with(|o| o.close(channel))
    }
    pub fn open_stream(
        &self,
        authority: Authority,
        local_port: u16,
        peer: Endpoint,
        expires_ms: u64,
        now_ms: u64,
    ) -> Result<StreamChannel, Error> {
        self.with(|o| o.open_stream(authority, local_port, peer, expires_ms, now_ms))
    }
    pub fn stream_state(&self, channel: StreamChannel, now_ms: u64) -> Result<StreamState, Error> {
        self.with(|o| o.stream_state(channel, now_ms))
    }
    pub fn read_stream(
        &self,
        channel: StreamChannel,
        out: &mut [u8],
        now_ms: u64,
    ) -> Result<Option<usize>, Error> {
        self.with(|o| o.read_stream(channel, out, now_ms))
    }
    pub fn write_stream(
        &self,
        channel: StreamChannel,
        bytes: &[u8],
        now_ms: u64,
    ) -> Result<usize, Error> {
        self.with(|o| o.write_stream(channel, bytes, now_ms))
    }
    pub fn stream_pending(&self, channel: StreamChannel, now_ms: u64) -> Result<usize, Error> {
        self.with(|o| o.stream_pending(channel, now_ms))
    }
    pub fn close_stream(&self, channel: StreamChannel) -> Result<(), Error> {
        self.with(|o| o.close_stream(channel))
    }
    pub fn next_deadline_ms(&self) -> Result<Option<u64>, Error> {
        self.with(|o| Ok(o.next_deadline_ms()))
    }
    pub fn revoke(&self, authority: Authority, epoch: u64) -> Result<(), Error> {
        self.with(|o| o.revoke(authority, epoch))
    }
}

impl<D: NetworkDevice> NetworkOwner<D> {
    pub fn new(
        device: D,
        config: Configuration,
        epochs: Epochs,
        now_ms: u64,
        seed: u64,
    ) -> Result<Self, Error> {
        Self::with_mtu(device, config, epochs, now_ms, seed, 1500)
    }
    /// IP MTU after any admitted transform overhead; Ethernet header is added
    /// separately. IPv6's minimum remains 1280, never silently fragmented.
    pub fn with_mtu(
        device: D,
        config: Configuration,
        epochs: Epochs,
        now_ms: u64,
        seed: u64,
        ip_mtu: usize,
    ) -> Result<Self, Error> {
        if !(1280..=1500).contains(&ip_mtu) {
            return Err(Error::Configuration);
        }
        if epochs.application == 0
            || epochs.system == 0
            || now_ms > i64::MAX as u64
            || (config.ipv4.is_none() && config.ipv6.is_none())
            || config
                .ipv4
                .is_some_and(|(addr, prefix)| prefix > 32 || !Address::V4(addr).specified_unicast())
            || config.ipv6.is_some_and(|(addr, prefix)| {
                prefix > 128 || !Address::V6(addr).specified_unicast()
            })
            || config
                .gateway4
                .is_some_and(|addr| config.ipv4.is_none() || !Address::V4(addr).specified_unicast())
            || config
                .gateway6
                .is_some_and(|addr| config.ipv6.is_none() || !Address::V6(addr).specified_unicast())
        {
            return Err(Error::Configuration);
        }
        let hardware = match config.medium {
            LinkMedium::Ethernet => {
                let mac = device.address();
                if mac == [0; 6] || mac[0] & 1 != 0 {
                    return Err(Error::Configuration);
                }
                HardwareAddress::Ethernet(EthernetAddress(mac))
            }
            LinkMedium::Ip => HardwareAddress::Ip,
        };
        let mut device = Transport::new(device, config.medium, ip_mtu);
        let mut settings = Config::new(hardware);
        settings.random_seed = seed;
        let mut interface =
            Interface::new(settings, &mut device, Instant::from_millis(now_ms as i64));
        let mut address_failed = false;
        interface.update_ip_addrs(|addresses| {
            if let Some((address, prefix)) = config.ipv4 {
                address_failed |= addresses
                    .push(IpCidr::new(Address::V4(address).ip(), prefix))
                    .is_err();
            }
            if let Some((address, prefix)) = config.ipv6 {
                address_failed |= addresses
                    .push(IpCidr::new(Address::V6(address).ip(), prefix))
                    .is_err();
            }
        });
        if address_failed {
            return Err(Error::Capacity);
        }
        if let Some(gateway) = config.gateway4 {
            interface
                .routes_mut()
                .add_default_ipv4_route(gateway.into())
                .map_err(|_| Error::Configuration)?;
        }
        if let Some(gateway) = config.gateway6 {
            interface
                .routes_mut()
                .add_default_ipv6_route(gateway.into())
                .map_err(|_| Error::Configuration)?;
        }
        let mut sockets = SocketSet::new(Vec::with_capacity(CHANNELS + STREAMS));
        let datagram_handles = core::array::from_fn(|_| {
            sockets.add(udp::Socket::new(
                udp::PacketBuffer::new(
                    vec![udp::PacketMetadata::EMPTY; 1],
                    vec![0; DATAGRAM_BYTES],
                ),
                udp::PacketBuffer::new(
                    vec![udp::PacketMetadata::EMPTY; 1],
                    vec![0; DATAGRAM_BYTES],
                ),
            ))
        });
        let stream_handles = core::array::from_fn(|_| {
            let mut socket = tcp::Socket::new(
                tcp::SocketBuffer::new(vec![0; STREAM_BYTES]),
                tcp::SocketBuffer::new(vec![0; STREAM_BYTES]),
            );
            socket.set_nagle_enabled(false);
            sockets.add(socket)
        });
        Ok(Self {
            device,
            interface,
            config,
            epochs,
            slots: [const { Slot::empty() }; CHANNELS],
            streams: [None; STREAMS],
            sockets,
            datagram_handles,
            stream_handles,
            next_poll: None,
            last_shared_poll: None,
            interrupt_source: D::interrupt_count,
            harvested_interrupt: None,
            serial: 0,
            now: now_ms,
            faulted: false,
        })
    }

    fn advance(&mut self, now: u64) -> Result<(), Error> {
        if now < self.now || now > i64::MAX as u64 {
            self.faulted = true;
            self.clear_all();
            return Err(Error::Clock);
        }
        if self.faulted {
            return Err(Error::Device);
        }
        self.now = now;
        for (slot, handle) in self.slots.iter_mut().zip(self.datagram_handles) {
            if slot
                .admission
                .is_some_and(|a| a.expires.is_some_and(|expiry| now >= expiry))
            {
                slot.clear();
                self.sockets
                    .get_mut::<udp::Socket>(handle)
                    .close_and_clear_sensitive();
            }
        }
        for index in 0..STREAMS {
            if self.streams[index].is_some_and(|s| now >= s.expires) {
                self.clear_stream(index);
            }
        }
        Ok(())
    }

    /// Called by the trusted supervisor after checking the requesting service.
    /// The destination is fixed for this channel; it cannot become a raw socket.
    pub fn open(
        &mut self,
        authority: Authority,
        local_port: u16,
        peer: Endpoint,
        expires_ms: Option<u64>,
        now: u64,
    ) -> Result<Channel, Error> {
        self.advance(now)?;
        if local_port == 0
            || peer.port == 0
            || !peer.address.specified_unicast()
            || expires_ms.is_some_and(|e| e <= now)
        {
            return Err(Error::Configuration);
        }
        let _local_address = match peer.address {
            Address::V4(_) => self.config.ipv4.map(|(a, _)| Address::V4(a).ip()),
            Address::V6(_) => self.config.ipv6.map(|(a, _)| Address::V6(a).ip()),
        }
        .ok_or(Error::Configuration)?;
        let handle = self.reserve(
            authority,
            local_port,
            match peer.address {
                Address::V4(_) => self.config.ipv4.map(|(a, _)| Address::V4(a)),
                Address::V6(_) => self.config.ipv6.map(|(a, _)| Address::V6(a)),
            }
            .ok_or(Error::Configuration)?,
            expires_ms,
            now,
        )?;
        self.bind_peer(handle, peer, now)?;
        Ok(handle)
    }
    /// Reserve a local UDP endpoint without admitting any remote traffic.
    pub fn reserve(
        &mut self,
        authority: Authority,
        local_port: u16,
        local_address: Address,
        expires_ms: Option<u64>,
        now: u64,
    ) -> Result<Channel, Error> {
        self.advance(now)?;
        if local_port == 0 || expires_ms.is_some_and(|e| e <= now) {
            return Err(Error::Configuration);
        }
        let configured = match local_address {
            Address::V4(a) => self.config.ipv4.is_some_and(|c| c.0 == a),
            Address::V6(a) => self.config.ipv6.is_some_and(|c| c.0 == a),
        };
        if !configured {
            return Err(Error::Configuration);
        }
        let local = IpListenEndpoint {
            addr: Some(local_address.ip()),
            port: local_port,
        };
        if self
            .slots
            .iter()
            .any(|slot| slot.admission.is_some_and(|a| a.local == local))
        {
            return Err(Error::Configuration);
        }
        let slot = self
            .slots
            .iter()
            .position(|s| s.admission.is_none())
            .ok_or(Error::Capacity)?;
        self.serial = self.serial.checked_add(1).ok_or(Error::Capacity)?;
        let handle = Channel {
            slot: slot as u8,
            serial: self.serial,
            epoch: self.epochs.get(authority),
            authority,
        };
        self.slots[slot].admission = Some(Admission {
            handle,
            local,
            peer: None,
            expires: expires_ms,
        });
        Ok(handle)
    }
    /// Immutable binding: a different peer requires a fresh reservation/handle.
    /// This cannot retarget queued application data after an authorization check.
    pub fn bind_peer(&mut self, handle: Channel, peer: Endpoint, now: u64) -> Result<(), Error> {
        self.advance(now)?;
        if peer.port == 0 || !peer.address.specified_unicast() {
            return Err(Error::Configuration);
        }
        let slot = self.slot(handle)?;
        let admission = slot.admission.as_mut().ok_or(Error::Revoked)?;
        if admission.peer.is_some() {
            return Err(Error::Configuration);
        }
        let family_ok = matches!(
            (admission.local.addr, peer.address),
            (Some(IpAddress::Ipv4(_)), Address::V4(_)) | (Some(IpAddress::Ipv6(_)), Address::V6(_))
        );
        if !family_ok {
            return Err(Error::Configuration);
        }
        admission.peer = Some(peer);
        Ok(())
    }

    fn slot(&mut self, handle: Channel) -> Result<&mut Slot, Error> {
        if self.epochs.get(handle.authority) != handle.epoch {
            return Err(Error::Revoked);
        }
        self.slots
            .get_mut(usize::from(handle.slot))
            .filter(|slot| slot.admission.is_some_and(|a| a.handle == handle))
            .ok_or(Error::Revoked)
    }
    pub fn close(&mut self, handle: Channel) -> Result<(), Error> {
        self.discard(handle)?;
        self.slot(handle)?.clear();
        Ok(())
    }
    pub fn discard(&mut self, channel: Channel) -> Result<(), Error> {
        let slot = self.slot(channel)?;
        slot.tx.clear();
        slot.rx.clear();
        self.sockets
            .get_mut::<udp::Socket>(self.datagram_handles[usize::from(channel.slot)])
            .close_and_clear_sensitive();
        Ok(())
    }
    pub fn send(&mut self, handle: Channel, packet: &[u8], now: u64) -> Result<(), Error> {
        self.advance(now)?;
        let slot = self.slot(handle)?;
        if slot.admission.is_none_or(|a| a.peer.is_none()) {
            return Err(Error::Closed);
        }
        slot.tx.push(packet)?;
        earlier(&mut self.next_poll, now.saturating_add(1));
        Ok(())
    }
    pub fn receive(
        &mut self,
        handle: Channel,
        output: &mut [u8],
        now: u64,
    ) -> Result<Option<usize>, Error> {
        self.advance(now)?;
        let slot = self.slot(handle)?;
        let Some(packet) = slot.rx.peek() else {
            return Ok(None);
        };
        if output.len() < packet.len() {
            return Err(Error::BufferTooSmall);
        }
        let n = packet.len();
        output[..n].copy_from_slice(packet);
        slot.rx.pop();
        Ok(Some(n))
    }
    /// Generation must strictly advance. Revocation scrubs queued private bytes
    /// before any subsequent device access or publication.
    pub fn revoke(&mut self, authority: Authority, epoch: u64) -> Result<(), Error> {
        if epoch <= self.epochs.get(authority) {
            return Err(Error::Configuration);
        }
        match authority {
            Authority::Application => self.epochs.application = epoch,
            Authority::System => self.epochs.system = epoch,
        }
        for (slot, handle) in self.slots.iter_mut().zip(self.datagram_handles) {
            if slot
                .admission
                .is_some_and(|a| a.handle.authority == authority)
            {
                slot.clear();
                self.sockets
                    .get_mut::<udp::Socket>(handle)
                    .close_and_clear_sensitive();
            }
        }
        for index in 0..STREAMS {
            if self.streams[index].is_some_and(|s| s.handle.authority == authority) {
                self.clear_stream(index);
            }
        }
        Ok(())
    }

    /// Bind an IRQ event stamp before any harvest. The supervisor's source is
    /// an atomic metadata read only: no I/O, allocation or mutable owner borrow.
    /// Drivers without diagnostic counters can use their host IRQ wake stamp.
    pub fn set_interrupt_source(&mut self, source: fn() -> Option<u64>) -> Result<(), Error> {
        if self.last_shared_poll.is_some() {
            return Err(Error::Configuration);
        }
        self.interrupt_source = source;
        self.harvested_interrupt = None;
        Ok(())
    }

    pub fn next_deadline_ms(&self) -> Option<u64> {
        if (self.interrupt_source)() != self.harvested_interrupt {
            // An acknowledged IRQ is work until a real packet slice starts.
            // Repeated callers in one ms cannot spend another packet budget;
            // retain one future harvest instead of consuming the event stamp.
            let harvest = self
                .last_shared_poll
                .map_or(self.now, |at| at.saturating_add(1));
            Some(self.next_poll.map_or(harvest, |at| at.min(harvest)))
        } else {
            self.next_poll
        }
    }

    pub fn open_stream(
        &mut self,
        authority: Authority,
        local_port: u16,
        peer: Endpoint,
        expires_ms: u64,
        now: u64,
    ) -> Result<StreamChannel, Error> {
        self.advance(now)?;
        if local_port == 0
            || peer.port == 0
            || !peer.address.specified_unicast()
            || expires_ms <= now
            || expires_ms > i64::MAX as u64
        {
            return Err(Error::Configuration);
        }
        let local = match peer.address {
            Address::V4(_) => self.config.ipv4.map(|(a, _)| Address::V4(a).ip()),
            Address::V6(_) => self.config.ipv6.map(|(a, _)| Address::V6(a).ip()),
        }
        .ok_or(Error::Configuration)?;
        if self
            .streams
            .iter()
            .flatten()
            .any(|a| a.local_port == local_port && a.peer.address == peer.address)
        {
            return Err(Error::Configuration);
        }
        let slot = self
            .streams
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)?;
        let serial = self.serial.checked_add(1).ok_or(Error::Capacity)?;
        let channel = StreamChannel {
            slot: slot as u8,
            serial,
            epoch: self.epochs.get(authority),
            authority,
        };
        self.sockets
            .get_mut::<tcp::Socket>(self.stream_handles[slot])
            .connect(self.interface.context(), peer.ip(), (local, local_port))
            .map_err(|_| Error::Configuration)?;
        self.streams[slot] = Some(StreamAdmission {
            handle: channel,
            expires: expires_ms,
            local_port,
            peer,
        });
        self.serial = serial;
        earlier(&mut self.next_poll, now);
        Ok(channel)
    }
    fn stream_index(&self, handle: StreamChannel) -> Result<usize, Error> {
        let slot = usize::from(handle.slot);
        if self.epochs.get(handle.authority) != handle.epoch
            || self
                .streams
                .get(slot)
                .and_then(|s| *s)
                .is_none_or(|s| s.handle != handle)
        {
            return Err(Error::Revoked);
        }
        Ok(slot)
    }
    fn clear_stream(&mut self, slot: usize) {
        self.sockets
            .get_mut::<tcp::Socket>(self.stream_handles[slot])
            .abort_and_clear_sensitive();
        self.streams[slot] = None;
    }
    pub fn close_stream(&mut self, handle: StreamChannel) -> Result<(), Error> {
        let slot = self.stream_index(handle)?;
        self.clear_stream(slot);
        Ok(())
    }
    pub fn finish_stream(&mut self, handle: StreamChannel, now: u64) -> Result<(), Error> {
        self.advance(now)?;
        let slot = self.stream_index(handle)?;
        self.sockets
            .get_mut::<tcp::Socket>(self.stream_handles[slot])
            .close();
        earlier(&mut self.next_poll, now);
        Ok(())
    }
    pub fn stream_state(&mut self, handle: StreamChannel, now: u64) -> Result<StreamState, Error> {
        self.advance(now)?;
        let socket = self
            .sockets
            .get::<tcp::Socket>(self.stream_handles[self.stream_index(handle)?]);
        Ok(match socket.state() {
            tcp::State::SynSent | tcp::State::SynReceived => StreamState::Connecting,
            tcp::State::Established => StreamState::Established,
            tcp::State::CloseWait => StreamState::PeerClosed,
            _ => StreamState::Closed,
        })
    }
    /// None is backpressure; Some(0) is EOF. No caller buffer is exposed to DMA.
    pub fn read_stream(
        &mut self,
        handle: StreamChannel,
        out: &mut [u8],
        now: u64,
    ) -> Result<Option<usize>, Error> {
        self.advance(now)?;
        let slot = self.stream_index(handle)?;
        let socket = self
            .sockets
            .get_mut::<tcp::Socket>(self.stream_handles[slot]);
        if out.is_empty() {
            return Ok(Some(0));
        }
        if socket.can_recv() {
            let n = socket
                .recv(|data| {
                    let n = data.len().min(out.len());
                    out[..n].copy_from_slice(&data[..n]);
                    data[..n].zeroize();
                    (n, n)
                })
                .map_err(|_| Error::Closed)?;
            Ok(Some(n))
        } else if !socket.may_recv() && socket.state() != tcp::State::SynSent {
            Ok(Some(0))
        } else {
            Ok(None)
        }
    }
    /// Returns zero on backpressure. A write is queued, not confirmed by a peer.
    pub fn write_stream(
        &mut self,
        handle: StreamChannel,
        input: &[u8],
        now: u64,
    ) -> Result<usize, Error> {
        self.advance(now)?;
        let slot = self.stream_index(handle)?;
        let socket = self
            .sockets
            .get_mut::<tcp::Socket>(self.stream_handles[slot]);
        if socket.can_send() {
            let n = socket.send_slice(input).map_err(|_| Error::Closed)?;
            earlier(&mut self.next_poll, now);
            Ok(n)
        } else if socket.may_send() || socket.state() == tcp::State::SynSent {
            Ok(0)
        } else {
            Err(Error::Closed)
        }
    }
    pub fn stream_pending(&mut self, handle: StreamChannel, now: u64) -> Result<usize, Error> {
        self.advance(now)?;
        let slot = self.stream_index(handle)?;
        Ok(self
            .sockets
            .get::<tcp::Socket>(self.stream_handles[slot])
            .send_queue())
    }

    pub fn poll(&mut self, now: u64) -> Result<Progress, Error> {
        self.advance(now)?;
        // Snapshot at the beginning, not the end: an IRQ arriving while this
        // bounded slice runs still needs a later harvest. Clock/deadline reads
        // and the duplicate-poll gate above never consume this obligation.
        self.harvested_interrupt = (self.interrupt_source)();
        self.last_shared_poll = Some(now);
        self.device.rx_budget = PACKETS_PER_POLL;
        self.device.tx_budget = PACKETS_PER_POLL;
        self.device.backpressure = false;
        let at = Instant::from_millis(now as i64);
        let mut report = Progress::default();
        for (slot, handle) in self.slots.iter().zip(self.datagram_handles) {
            let socket = self.sockets.get_mut::<udp::Socket>(handle);
            if let Some(admission) = slot.admission
                && let Some(peer) = admission.peer
            {
                if !socket.is_open() {
                    socket
                        .bind(admission.local)
                        .map_err(|_| Error::Configuration)?;
                }
                if let Some(packet) = slot.tx.peek() {
                    socket
                        .send_slice(packet, peer.ip())
                        .map_err(|_| Error::Capacity)?;
                }
            }
        }
        self.interface.poll_maintenance(at);
        for _ in 0..PACKETS_PER_POLL {
            if self
                .interface
                .poll_ingress_single(at, &mut self.device, &mut self.sockets)
                == PollIngressSingleResult::None
            {
                break;
            }
        }
        self.interface
            .poll_egress(at, &mut self.device, &mut self.sockets);
        report.next_poll_ms = self
            .interface
            .poll_at(at, &self.sockets)
            .map(|d| (d.total_millis().max(0) as u64).max(now.saturating_add(1)));
        for (slot, handle) in self.slots.iter_mut().zip(self.datagram_handles) {
            let socket = self.sockets.get_mut::<udp::Socket>(handle);
            if let Some(admission) = slot.admission {
                if slot.tx.peek().is_some() && socket.can_send() {
                    slot.tx.pop();
                    report.submitted += 1;
                }
                if let Ok((packet, metadata)) = socket.recv() {
                    if admission
                        .peer
                        .is_some_and(|peer| metadata.endpoint == peer.ip())
                        && slot.rx.push(packet).is_ok()
                    {
                        report.received += 1;
                    } else {
                        report.discarded += 1;
                    }
                }
                if slot.tx.peek().is_some() && (socket.can_send() || report.next_poll_ms.is_none())
                {
                    earlier(&mut report.next_poll_ms, now.saturating_add(1));
                }
                if let Some(expiry) = admission.expires {
                    earlier(&mut report.next_poll_ms, expiry);
                }
            }
            // UDP is a temporary view of our owned queues; erase even consumed bytes.
            socket.close_and_clear_sensitive();
        }
        for slot in 0..STREAMS {
            if let Some(admission) = self.streams[slot] {
                let socket = self
                    .sockets
                    .get_mut::<tcp::Socket>(self.stream_handles[slot]);
                if socket.state() == tcp::State::Closed && !socket.can_recv() {
                    // Keep the handle long enough for its owner to observe EOF,
                    // but release all payload, including previously ACKed bytes.
                    socket.abort_and_clear_sensitive();
                }
                earlier(&mut report.next_poll_ms, admission.expires);
            }
        }
        self.device.rx.zeroize();
        if self.device.rx_budget == 0 || self.device.backpressure {
            earlier(&mut report.next_poll_ms, now.saturating_add(1));
        }
        if self.device.failed {
            self.faulted = true;
            self.clear_all();
            return Err(Error::Device);
        }
        self.next_poll = report.next_poll_ms;
        report.next_poll_ms = self.next_deadline_ms();
        Ok(report)
    }
    fn clear_all(&mut self) {
        for (slot, handle) in self.slots.iter_mut().zip(self.datagram_handles) {
            slot.clear();
            self.sockets
                .get_mut::<udp::Socket>(handle)
                .close_and_clear_sensitive();
        }
        for slot in 0..STREAMS {
            self.clear_stream(slot);
        }
    }
}

impl<D: NetworkDevice> Drop for NetworkOwner<D> {
    fn drop(&mut self) {
        self.clear_all();
        self.device.rx.zeroize();
    }
}
fn earlier(deadline: &mut Option<u64>, candidate: u64) {
    *deadline = Some(deadline.map_or(candidate, |d| d.min(candidate)));
}

struct Transport<D> {
    device: D,
    medium: LinkMedium,
    ip_mtu: usize,
    rx: [u8; FRAME_BYTES],
    failed: bool,
    rx_budget: usize,
    tx_budget: usize,
    backpressure: bool,
}
impl<D> Transport<D> {
    fn new(device: D, medium: LinkMedium, ip_mtu: usize) -> Self {
        Self {
            device,
            medium,
            ip_mtu,
            rx: [0; FRAME_BYTES],
            failed: false,
            rx_budget: 0,
            tx_budget: 0,
            backpressure: false,
        }
    }
}
struct Rx<'a>(&'a mut [u8]);
impl RxToken for Rx<'_> {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        let result = f(self.0);
        self.0.zeroize();
        result
    }
}
struct Tx<'a, D> {
    device: &'a mut D,
    failed: &'a mut bool,
    budget: &'a mut usize,
}
impl<D: NetworkDevice> TxToken for Tx<'_, D> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        // smoltcp emits at most the MTU reported by this adapter.
        let mut bytes = zeroize::Zeroizing::new([0; FRAME_BYTES]);
        let result = f(&mut bytes[..len]);
        *self.budget = self.budget.saturating_sub(1);
        if self.device.transmit(&bytes[..len]).is_err() {
            *self.failed = true;
        }
        result
    }
}
impl<D: NetworkDevice> Device for Transport<D> {
    type RxToken<'a>
        = Rx<'a>
    where
        Self: 'a;
    type TxToken<'a>
        = Tx<'a, D>
    where
        Self: 'a;
    fn receive(&mut self, _: Instant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        if self.rx_budget == 0 || self.tx_budget == 0 || self.failed {
            return None;
        }
        match self.device.can_transmit() {
            Ok(true) => {}
            Ok(false) => {
                self.backpressure = true;
                return None;
            }
            Err(_) => {
                self.failed = true;
                return None;
            }
        }
        self.rx_budget -= 1;
        match self.device.receive(&mut self.rx) {
            Ok(Some(n)) if n <= self.rx.len() => Some((
                Rx(&mut self.rx[..n]),
                Tx {
                    device: &mut self.device,
                    failed: &mut self.failed,
                    budget: &mut self.tx_budget,
                },
            )),
            Ok(None) => None,
            _ => {
                self.failed = true;
                None
            }
        }
    }
    fn transmit(&mut self, _: Instant) -> Option<Self::TxToken<'_>> {
        if self.tx_budget == 0 || self.failed {
            return None;
        }
        match self.device.can_transmit() {
            Ok(true) => Some(Tx {
                device: &mut self.device,
                failed: &mut self.failed,
                budget: &mut self.tx_budget,
            }),
            Ok(false) => {
                self.backpressure = true;
                None
            }
            Err(_) => {
                self.failed = true;
                None
            }
        }
    }
    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = match self.medium {
            LinkMedium::Ethernet => Medium::Ethernet,
            LinkMedium::Ip => Medium::Ip,
        };
        caps.max_transmission_unit = match self.medium {
            LinkMedium::Ethernet => self.ip_mtu + 14,
            LinkMedium::Ip => self.ip_mtu,
        };
        caps.max_burst_size = Some(1);
        caps
    }
}
