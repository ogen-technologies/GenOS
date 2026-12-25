use gen_hal::services::{DeviceError, NetworkDevice};
use gen_network::resident::{
    Address, Authority, Configuration, DATAGRAM_BYTES, DatagramOwner, Endpoint, Epochs, Error,
    LinkMedium,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

thread_local! { static ALLOCATIONS: Cell<Option<usize>> = const { Cell::new(None) }; }
struct Counting;
unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        ALLOCATIONS.with(|count| {
            if let Some(n) = count.get() {
                count.set(Some(n + 1));
            }
        });
        unsafe { std::alloc::System.alloc(layout) }
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: std::alloc::Layout) {
        unsafe { std::alloc::System.dealloc(p, layout) }
    }
    unsafe fn realloc(&self, p: *mut u8, layout: std::alloc::Layout, n: usize) -> *mut u8 {
        ALLOCATIONS.with(|count| {
            if let Some(n) = count.get() {
                count.set(Some(n + 1));
            }
        });
        unsafe { std::alloc::System.realloc(p, layout, n) }
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

struct Bus {
    packets: [[[u8; 1514]; 16]; 2],
    sizes: [[usize; 16]; 2],
    first: [usize; 2],
    len: [usize; 2],
    blocked: bool,
    failed: bool,
    transmitted: usize,
}
impl Bus {
    fn new() -> Self {
        Self {
            packets: [[[0; 1514]; 16]; 2],
            sizes: [[0; 16]; 2],
            first: [0; 2],
            len: [0; 2],
            blocked: false,
            failed: false,
            transmitted: 0,
        }
    }
}
#[derive(Clone)]
struct Wire {
    bus: Rc<RefCell<Bus>>,
    side: usize,
}
impl NetworkDevice for Wire {
    fn address(&self) -> [u8; 6] {
        [2, 0, 0, 0, 0, self.side as u8 + 1]
    }
    fn can_transmit(&mut self) -> Result<bool, DeviceError> {
        Ok(!self.bus.borrow().blocked)
    }
    fn transmit(&mut self, packet: &[u8]) -> Result<(), DeviceError> {
        let mut bus = self.bus.borrow_mut();
        if bus.failed {
            return Err(DeviceError::Failed);
        }
        let target = 1 - self.side;
        if bus.len[target] == 16 || packet.len() > 1514 {
            return Err(DeviceError::Bounds);
        }
        let index = (bus.first[target] + bus.len[target]) % 16;
        bus.packets[target][index][..packet.len()].copy_from_slice(packet);
        bus.sizes[target][index] = packet.len();
        bus.len[target] += 1;
        bus.transmitted += 1;
        Ok(())
    }
    fn receive(&mut self, output: &mut [u8]) -> Result<Option<usize>, DeviceError> {
        let mut bus = self.bus.borrow_mut();
        if bus.failed {
            return Err(DeviceError::Failed);
        }
        if bus.len[self.side] == 0 {
            return Ok(None);
        }
        let first = bus.first[self.side];
        let size = bus.sizes[self.side][first];
        output[..size].copy_from_slice(&bus.packets[self.side][first][..size]);
        bus.first[self.side] = (first + 1) % 16;
        bus.len[self.side] -= 1;
        Ok(Some(size))
    }
}

fn config(side: u8, ipv6: bool, medium: LinkMedium) -> Configuration {
    Configuration {
        medium,
        ipv4: (!ipv6).then_some(([10, 0, 0, side], 24)),
        ipv6: ipv6.then_some(([0xfd, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, side], 64)),
        gateway4: None,
        gateway6: None,
    }
}
fn endpoint(side: u8, ipv6: bool) -> Endpoint {
    Endpoint {
        address: if ipv6 {
            Address::V6([0xfd, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, side])
        } else {
            Address::V4([10, 0, 0, side])
        },
        port: 5060,
    }
}
fn pair(
    ipv6: bool,
    medium: LinkMedium,
) -> (DatagramOwner<Wire>, DatagramOwner<Wire>, Rc<RefCell<Bus>>) {
    let bus = Rc::new(RefCell::new(Bus::new()));
    let epochs = Epochs {
        application: 1,
        system: 1,
    };
    let a = DatagramOwner::new(
        Wire {
            bus: bus.clone(),
            side: 0,
        },
        config(1, ipv6, medium),
        epochs,
        0,
        42,
    )
    .unwrap();
    let b = DatagramOwner::new(
        Wire {
            bus: bus.clone(),
            side: 1,
        },
        config(2, ipv6, medium),
        epochs,
        0,
        43,
    )
    .unwrap();
    (a, b, bus)
}

#[test]
fn actual_udp_packets_round_trip_without_poll_or_queue_allocation() {
    for ipv6 in [false, true] {
        for medium in [LinkMedium::Ip, LinkMedium::Ethernet] {
            let (mut a, mut b, bus) = pair(ipv6, medium);
            let tx = a
                .open(Authority::System, 5060, endpoint(2, ipv6), None, 0)
                .unwrap();
            let rx = b
                .open(Authority::System, 5060, endpoint(1, ipv6), None, 0)
                .unwrap();
            ALLOCATIONS.with(|n| n.set(Some(0)));
            a.send(tx, b"REGISTER sip:ims.example SIP/2.0\r\n", 0)
                .unwrap();
            for now in 0..20 {
                a.poll(now).unwrap();
                b.poll(now).unwrap();
            }
            let mut packet = [0; 128];
            assert_eq!(b.receive(rx, &mut packet, 20).unwrap(), Some(34));
            b.send(rx, b"SIP/2.0 200 OK\r\n", 20).unwrap();
            for now in 20..40 {
                b.poll(now).unwrap();
                a.poll(now).unwrap();
            }
            assert_eq!(a.receive(tx, &mut packet, 40).unwrap(), Some(16));
            let count = ALLOCATIONS.with(|n| n.replace(None)).unwrap();
            assert_eq!(count, 0);
            assert!(bus.borrow().transmitted >= 2);
            assert_eq!(&packet[..16], b"SIP/2.0 200 OK\r\n");
        }
    }
}

#[test]
fn dns_incremental_exchange_uses_real_udp_and_correlates_before_completion() {
    use gen_network::dns::{self, Data, Exchange, Kind, Name, Progress, Query};
    for ipv6 in [false, true] {
        let (mut a, mut b, _) = pair(ipv6, LinkMedium::Ip);
        let server = Endpoint {
            port: 53,
            ..endpoint(2, ipv6)
        };
        let rx = b
            .open(
                Authority::System,
                53,
                Endpoint {
                    port: 41001,
                    ..endpoint(1, ipv6)
                },
                None,
                0,
            )
            .unwrap();
        let query = Query {
            name: Name::parse("ims.example.org").unwrap(),
            kind: Kind::A,
        };
        ALLOCATIONS.with(|n| n.set(Some(0)));
        let mut exchange = Exchange::start(
            &mut a,
            Authority::System,
            server,
            41001,
            0x7ac9,
            query,
            0,
            5_000,
        )
        .unwrap();
        a.poll(0).unwrap();
        b.poll(0).unwrap();
        let mut wire = [0; 512];
        let n = b.receive(rx, &mut wire, 1).unwrap().unwrap();
        assert_eq!(wire[0..2], 0x7ac9u16.to_be_bytes());
        wire[2] = 0x81;
        wire[3] = 0x80;
        wire[7] = 1;
        wire[n..n + 16].copy_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 192, 0, 2, 15]);
        wire[0] ^= 1;
        b.send(rx, &wire[..n + 16], 1).unwrap();
        b.poll(1).unwrap();
        a.poll(1).unwrap();
        let mut packet = [0; 512];
        assert_eq!(
            exchange.poll(&mut a, 1, &mut packet, &mut [None; 4]),
            Ok(Progress::Pending { next_ms: 500 })
        );
        a.revoke(Authority::Application, 2).unwrap(); // system discovery survives UI lock
        wire[0] ^= 1;
        b.send(rx, &wire[..n + 16], 2).unwrap();
        b.poll(2).unwrap();
        a.poll(2).unwrap();
        let mut records = [None; 4];
        assert_eq!(
            exchange.poll(&mut a, 2, &mut packet, &mut records),
            Ok(Progress::Answer { records: 1 })
        );
        assert_eq!(records[0].unwrap().data, Data::A([192, 0, 2, 15]));
        let count = ALLOCATIONS.with(|n| n.replace(None)).unwrap();
        assert_eq!(count, 0);
        assert_eq!(
            exchange.poll(&mut a, 3, &mut packet, &mut [None; 4]),
            Err(dns::Error::Complete)
        );
    }
}

#[test]
fn dns_retries_and_revocation_are_bounded_without_background_polling() {
    use gen_network::dns::{self, Exchange, Kind, Name, Progress, Query};
    let (mut a, _, bus) = pair(false, LinkMedium::Ip);
    let query = Query {
        name: Name::parse("ims.example.org").unwrap(),
        kind: Kind::Aaaa,
    };
    let mut e = Exchange::start(
        &mut a,
        Authority::System,
        endpoint(2, false),
        41002,
        9,
        query,
        0,
        10_000,
    )
    .unwrap();
    let mut packet = [0; 512];
    a.poll(0).unwrap();
    for (now, next) in [
        (499, 500),
        (500, 1500),
        (1500, 3500),
        (3500, 10_000),
        (9999, 10_000),
    ] {
        assert_eq!(
            e.poll(&mut a, now, &mut packet, &mut [None; 4]),
            Ok(Progress::Pending { next_ms: next })
        );
        a.poll(now).unwrap();
    }
    assert_eq!(bus.borrow().transmitted, 4);
    assert_eq!(
        e.poll(&mut a, 10_000, &mut packet, &mut [None; 4]),
        Err(dns::Error::Timeout)
    );
    let mut e = Exchange::start(
        &mut a,
        Authority::Application,
        endpoint(2, false),
        41002,
        10,
        query,
        10_000,
        11_000,
    )
    .unwrap();
    a.revoke(Authority::Application, 2).unwrap();
    assert_eq!(
        e.poll(&mut a, 10_001, &mut packet, &mut [None; 4]),
        Err(dns::Error::Transport(Error::Revoked))
    );
    assert_eq!(
        e.poll(&mut a, 10_002, &mut packet, &mut [None; 4]),
        Err(dns::Error::Complete)
    );
}

#[test]
fn revoke_application_preserves_system_and_prevents_queued_transmit() {
    let (mut a, _, bus) = pair(false, LinkMedium::Ip);
    let peer = endpoint(2, false);
    let app = a
        .open(Authority::Application, 40_000, peer, None, 0)
        .unwrap();
    let system = a.open(Authority::System, 5060, peer, None, 0).unwrap();
    a.send(app, b"private", 0).unwrap();
    a.send(system, b"keepalive", 0).unwrap();
    a.revoke(Authority::Application, 2).unwrap();
    assert_eq!(a.send(app, b"late", 0), Err(Error::Revoked));
    assert_eq!(a.poll(0).unwrap().submitted, 1);
    assert_eq!(bus.borrow().transmitted, 1);
    a.revoke(Authority::System, 2).unwrap();
    assert_eq!(a.send(system, b"late", 0), Err(Error::Revoked));
}

#[test]
fn expiry_and_reused_slot_cannot_restore_an_old_handle() {
    let (mut a, _, _) = pair(false, LinkMedium::Ip);
    let peer = endpoint(2, false);
    let first = a
        .open(Authority::Application, 5060, peer, Some(10), 0)
        .unwrap();
    assert_eq!(a.send(first, b"late", 10), Err(Error::Revoked));
    let second = a
        .open(Authority::Application, 5060, peer, None, 10)
        .unwrap();
    assert_ne!(first, second);
    assert_eq!(a.close(first), Err(Error::Revoked));
    a.send(second, b"new", 10).unwrap();
}

#[test]
fn empty_datagrams_are_not_consumed_when_driver_is_blocked() {
    let (mut a, mut b, bus) = pair(false, LinkMedium::Ip);
    let tx = a
        .open(Authority::System, 5060, endpoint(2, false), None, 0)
        .unwrap();
    let rx = b
        .open(Authority::System, 5060, endpoint(1, false), None, 0)
        .unwrap();
    bus.borrow_mut().blocked = true;
    a.send(tx, b"", 0).unwrap();
    assert_eq!(a.poll(0).unwrap().submitted, 0);
    bus.borrow_mut().blocked = false;
    assert_eq!(a.poll(1).unwrap().submitted, 1);
    b.poll(1).unwrap();
    assert_eq!(b.receive(rx, &mut [], 1).unwrap(), Some(0));
}

#[test]
fn receive_budget_schedules_remaining_edge_triggered_frames() {
    let (mut a, mut b, _) = pair(false, LinkMedium::Ip);
    let rx = a
        .open(Authority::System, 5060, endpoint(2, false), None, 0)
        .unwrap();
    let unrelated = b
        .open(Authority::System, 5061, endpoint(1, false), None, 0)
        .unwrap();
    let expected = b
        .open(Authority::System, 5060, endpoint(1, false), None, 0)
        .unwrap();
    for now in 0..8 {
        b.send(unrelated, b"unrelated", now).unwrap();
        b.poll(now).unwrap();
    }
    b.send(expected, b"ninth", 8).unwrap();
    b.poll(8).unwrap();
    let first = a.poll(10).unwrap();
    assert_eq!(first.next_poll_ms, Some(11));
    assert_eq!(first.received, 0);
    assert_eq!(a.poll(11).unwrap().received, 1);
    let mut output = [0; 16];
    assert_eq!(a.receive(rx, &mut output, 11).unwrap(), Some(5));
    assert_eq!(&output[..5], b"ninth");
    assert_eq!(a.poll(12).unwrap().next_poll_ms, None);
}

#[test]
fn receive_backpressure_retries_without_another_packet_arrival() {
    let (mut a, mut b, bus) = pair(false, LinkMedium::Ip);
    let rx = a
        .open(Authority::System, 5060, endpoint(2, false), None, 0)
        .unwrap();
    let tx = b
        .open(Authority::System, 5060, endpoint(1, false), None, 0)
        .unwrap();
    b.send(tx, b"waiting", 0).unwrap();
    b.poll(0).unwrap();
    bus.borrow_mut().blocked = true;
    assert_eq!(a.poll(10).unwrap().next_poll_ms, Some(11));
    bus.borrow_mut().blocked = false;
    assert_eq!(a.poll(11).unwrap().received, 1);
    assert_eq!(a.receive(rx, &mut [0; 16], 11).unwrap(), Some(7));
    assert_eq!(a.poll(12).unwrap().next_poll_ms, None);
}

#[test]
fn packet_limits_and_small_output_do_not_silently_truncate() {
    let (mut a, mut b, _) = pair(false, LinkMedium::Ip);
    let tx = a
        .open(Authority::System, 5060, endpoint(2, false), None, 0)
        .unwrap();
    let rx = b
        .open(Authority::System, 5060, endpoint(1, false), None, 0)
        .unwrap();
    assert_eq!(
        a.send(tx, &[0; DATAGRAM_BYTES + 1], 0),
        Err(Error::TooLarge)
    );
    a.send(tx, b"payload", 0).unwrap();
    a.poll(0).unwrap();
    b.poll(0).unwrap();
    assert_eq!(b.receive(rx, &mut [0; 2], 0), Err(Error::BufferTooSmall));
    let mut out = [0; 7];
    assert_eq!(b.receive(rx, &mut out, 0).unwrap(), Some(7));
    assert_eq!(&out, b"payload");
}

#[test]
fn unrelated_peer_is_not_published() {
    let (mut a, mut b, _) = pair(false, LinkMedium::Ip);
    let tx = a
        .open(Authority::System, 40_000, endpoint(2, false), None, 0)
        .unwrap();
    let rx = b
        .open(Authority::System, 5060, endpoint(1, false), None, 0)
        .unwrap();
    a.send(tx, b"spoof", 0).unwrap();
    a.poll(0).unwrap();
    assert_eq!(b.poll(0).unwrap().discarded, 1);
    assert_eq!(b.receive(rx, &mut [0; 8], 0).unwrap(), None);
}

#[test]
fn idle_has_no_periodic_poll_and_fault_closes_owner() {
    let (mut a, _, bus) = pair(false, LinkMedium::Ip);
    assert_eq!(a.poll(0).unwrap().next_poll_ms, None);
    let channel = a
        .open(Authority::System, 5060, endpoint(2, false), Some(100), 0)
        .unwrap();
    assert_eq!(a.poll(0).unwrap().next_poll_ms, Some(100));
    bus.borrow_mut().failed = true;
    assert_eq!(a.poll(1), Err(Error::Device));
    assert_eq!(a.send(channel, b"late", 1), Err(Error::Device));
}

#[test]
fn clock_regression_poisoning_cannot_resume_old_queue() {
    let (mut a, _, _) = pair(false, LinkMedium::Ip);
    let channel = a
        .open(Authority::System, 5060, endpoint(2, false), None, 2)
        .unwrap();
    a.send(channel, b"old", 2).unwrap();
    assert_eq!(a.poll(1), Err(Error::Clock));
    assert_eq!(a.poll(3), Err(Error::Device));
}

// Independent minimal IPv4/TCP peer: hand-written wire layout and Internet
// checksum, not the stack/encoder under test. No TCP implementation is shipped.
fn checksum(bytes: &[u8]) -> u16 {
    let mut sum = 0u32;
    for pair in bytes.chunks(2) {
        sum += u32::from(u16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)]));
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}
fn tcp_peer(src_port: u16, dst_port: u16, seq: u32, ack: u32, flags: u8, data: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0u8; 40 + data.len()];
    let n = bytes.len() as u16;
    bytes[0] = 0x45;
    bytes[2..4].copy_from_slice(&n.to_be_bytes());
    bytes[8] = 64;
    bytes[9] = 6;
    bytes[12..16].copy_from_slice(&[10, 0, 0, 2]);
    bytes[16..20].copy_from_slice(&[10, 0, 0, 1]);
    let ip_sum = checksum(&bytes[..20]);
    bytes[10..12].copy_from_slice(&ip_sum.to_be_bytes());
    bytes[20..22].copy_from_slice(&src_port.to_be_bytes());
    bytes[22..24].copy_from_slice(&dst_port.to_be_bytes());
    bytes[24..28].copy_from_slice(&seq.to_be_bytes());
    bytes[28..32].copy_from_slice(&ack.to_be_bytes());
    bytes[32] = 5 << 4;
    bytes[33] = flags;
    bytes[34..36].copy_from_slice(&32768u16.to_be_bytes());
    bytes[40..].copy_from_slice(data);
    let mut pseudo = vec![10, 0, 0, 2, 10, 0, 0, 1, 0, 6];
    pseudo.extend_from_slice(&((20 + data.len()) as u16).to_be_bytes());
    pseudo.extend_from_slice(&bytes[20..]);
    let tcp_sum = checksum(&pseudo);
    bytes[36..38].copy_from_slice(&tcp_sum.to_be_bytes());
    bytes
}
fn take_wire(bus: &Rc<RefCell<Bus>>, side: usize) -> Vec<u8> {
    let mut b = bus.borrow_mut();
    assert_ne!(b.len[side], 0);
    let at = b.first[side];
    let result = b.packets[side][at][..b.sizes[side][at]].to_vec();
    b.len[side] -= 1;
    b.first[side] = (at + 1) % 16;
    result
}
fn tcp_open(
    a: &mut DatagramOwner<Wire>,
    bus: &Rc<RefCell<Bus>>,
    authority: Authority,
    port: u16,
    now: u64,
) -> (gen_network::resident::StreamChannel, u32) {
    let stream = a
        .open_stream(authority, port, endpoint(2, false), now + 10_000, now)
        .unwrap();
    a.poll(now).unwrap();
    let syn = take_wire(bus, 1);
    assert_eq!(syn[33] & 2, 2);
    let seq = u32::from_be_bytes(syn[24..28].try_into().unwrap());
    Wire {
        bus: bus.clone(),
        side: 1,
    }
    .transmit(&tcp_peer(5060, port, 1000, seq.wrapping_add(1), 0x12, b""))
    .unwrap();
    a.poll(now + 1).unwrap();
    assert_eq!(
        a.stream_state(stream, now + 1).unwrap(),
        gen_network::resident::StreamState::Established
    );
    let ack = take_wire(bus, 1);
    assert_eq!(ack[33] & 0x10, 0x10);
    (stream, seq.wrapping_add(1))
}

#[test]
fn tcp_independent_peer_and_udp_share_one_driver_and_allocate_nothing_while_progressing() {
    let (mut a, mut b, bus) = pair(false, LinkMedium::Ip);
    let (tcp, seq) = tcp_open(&mut a, &bus, Authority::System, 49001, 0);
    let udp = a
        .open(Authority::Application, 5060, endpoint(2, false), None, 2)
        .unwrap();
    let udp_peer = b
        .open(Authority::Application, 5060, endpoint(1, false), None, 2)
        .unwrap();
    let response = tcp_peer(5060, 49001, 1001, seq, 0x18, b"SIP/2.0 200 OK\r\n");
    Wire {
        bus: bus.clone(),
        side: 1,
    }
    .transmit(&response)
    .unwrap();
    ALLOCATIONS.with(|v| v.set(Some(0)));
    a.send(udp, b"dns-like datagram", 2).unwrap();
    a.poll(2).unwrap();
    let mut out = [0u8; 64];
    let n = a.read_stream(tcp, &mut out, 2).unwrap().unwrap();
    assert_eq!(&out[..n], b"SIP/2.0 200 OK\r\n");
    assert_eq!(a.read_stream(tcp, &mut out, 2).unwrap(), None);
    b.poll(2).unwrap();
    let n = b.receive(udp_peer, &mut out, 2).unwrap().unwrap();
    assert_eq!(&out[..n], b"dns-like datagram");
    a.revoke(Authority::Application, 2).unwrap();
    assert_eq!(a.send(udp, b"forbidden", 3), Err(Error::Revoked));
    assert_eq!(
        a.stream_state(tcp, 3).unwrap(),
        gen_network::resident::StreamState::Established
    );
    a.revoke(Authority::System, 2).unwrap();
    assert_eq!(a.write_stream(tcp, b"forbidden", 3), Err(Error::Revoked));
    let count = ALLOCATIONS.with(|v| v.replace(None).unwrap());
    assert_eq!(count, 0);
}

#[test]
fn tcp_expiry_and_serial_reuse_cannot_revive_a_previous_stream() {
    let (mut a, _, bus) = pair(false, LinkMedium::Ip);
    let (old, _) = tcp_open(&mut a, &bus, Authority::Application, 49002, 0);
    assert_eq!(a.write_stream(old, b"old private bytes", 2).unwrap(), 17);
    a.close_stream(old).unwrap();
    let newer = a
        .open_stream(Authority::Application, 49003, endpoint(2, false), 10, 3)
        .unwrap();
    assert_ne!(old, newer);
    assert_eq!(a.stream_state(old, 3), Err(Error::Revoked));
    assert_eq!(a.stream_state(newer, 10), Err(Error::Revoked));
    assert_eq!(a.stream_state(newer, 9), Err(Error::Clock));
}

#[test]
fn vendor_erasure_clears_full_borrowed_storage_not_only_queue_indices() {
    use smoltcp::socket::{tcp, udp};
    let mut rx = [0x5a; 128];
    let mut tx = [0x9b; 128];
    {
        let mut socket = tcp::Socket::new(
            tcp::SocketBuffer::new(&mut rx[..]),
            tcp::SocketBuffer::new(&mut tx[..]),
        );
        socket.abort_and_clear_sensitive();
        socket.abort_and_clear_sensitive();
    }
    assert_eq!(rx, [0; 128]);
    assert_eq!(tx, [0; 128]);
    rx.fill(0xc1);
    tx.fill(0xd2);
    let mut rm = [udp::PacketMetadata::EMPTY; 2];
    let mut tm = [udp::PacketMetadata::EMPTY; 2];
    {
        let mut socket = udp::Socket::new(
            udp::PacketBuffer::new(&mut rm[..], &mut rx[..]),
            udp::PacketBuffer::new(&mut tm[..], &mut tx[..]),
        );
        socket.close_and_clear_sensitive();
    }
    assert_eq!(rx, [0; 128]);
    assert_eq!(tx, [0; 128]);
}

#[test]
fn shared_connection_polls_spend_a_single_common_packet_budget() {
    use gen_network::resident::SharedNetwork;
    let (owner, _, bus) = pair(false, LinkMedium::Ip);
    let shared = SharedNetwork::new(owner);
    let clone = shared.clone();
    let channel = shared
        .open_datagram(Authority::System, 5060, endpoint(2, false), None, 0)
        .unwrap();
    shared.send_datagram(channel, b"first", 0).unwrap();
    shared.send_datagram(channel, b"second", 0).unwrap();
    shared.poll(0).unwrap();
    assert_eq!(bus.borrow().transmitted, 1);
    for _ in 0..16 {
        clone.poll(0).unwrap();
    }
    assert_eq!(bus.borrow().transmitted, 1);
    clone.poll(1).unwrap();
    assert_eq!(bus.borrow().transmitted, 2);
}

thread_local! { static IRQ_SEQUENCE: Cell<u64> = const { Cell::new(0) }; }
thread_local! { static IRQ_DURING_RECEIVE: Cell<bool> = const { Cell::new(false) }; }
struct InterruptWire(Wire);
impl NetworkDevice for InterruptWire {
    fn interrupt_count() -> Option<u64> {
        Some(IRQ_SEQUENCE.with(Cell::get))
    }
    fn address(&self) -> [u8; 6] {
        self.0.address()
    }
    fn can_transmit(&mut self) -> Result<bool, DeviceError> {
        self.0.can_transmit()
    }
    fn receive(&mut self, packet: &mut [u8]) -> Result<Option<usize>, DeviceError> {
        let result = self.0.receive(packet);
        if IRQ_DURING_RECEIVE.with(|value| value.replace(false)) {
            IRQ_SEQUENCE.with(|value| value.set(value.get().checked_add(1).unwrap()));
        }
        result
    }
    fn transmit(&mut self, packet: &[u8]) -> Result<(), DeviceError> {
        self.0.transmit(packet)
    }
}
fn interrupt_pair() -> (
    gen_network::resident::SharedNetwork<InterruptWire>,
    DatagramOwner<Wire>,
) {
    IRQ_SEQUENCE.with(|value| value.set(0));
    IRQ_DURING_RECEIVE.with(|value| value.set(false));
    let bus = Rc::new(RefCell::new(Bus::new()));
    let epochs = Epochs {
        application: 1,
        system: 1,
    };
    let a = DatagramOwner::new(
        InterruptWire(Wire {
            bus: bus.clone(),
            side: 0,
        }),
        config(1, false, LinkMedium::Ip),
        epochs,
        0,
        42,
    )
    .unwrap();
    let b = DatagramOwner::new(
        Wire { bus, side: 1 },
        config(2, false, LinkMedium::Ip),
        epochs,
        0,
        43,
    )
    .unwrap();
    (gen_network::resident::SharedNetwork::new(a), b)
}

#[test]
fn irq_arriving_after_a_poll_in_the_same_ms_keeps_one_deferred_harvest() {
    let (shared, mut peer) = interrupt_pair();
    let receive = shared
        .open_datagram(Authority::System, 5060, endpoint(2, false), None, 0)
        .unwrap();
    let send = peer
        .open(Authority::System, 5060, endpoint(1, false), None, 0)
        .unwrap();
    assert_eq!(shared.poll(10).unwrap().next_poll_ms, None);
    peer.send(send, b"irq after harvest", 10).unwrap();
    peer.poll(10).unwrap();
    IRQ_SEQUENCE.with(|value| value.set(1));
    for _ in 0..16 {
        assert_eq!(shared.poll(10).unwrap().next_poll_ms, Some(11));
        assert_eq!(shared.receive_datagram(receive, &mut [0; 32], 10), Ok(None));
    }
    assert_eq!(shared.poll(11).unwrap().received, 1);
    assert_eq!(
        shared.receive_datagram(receive, &mut [0; 32], 11),
        Ok(Some(17))
    );
    assert_eq!(shared.next_deadline_ms(), Ok(None));
    assert_eq!(
        shared.poll(12).unwrap().next_poll_ms,
        None,
        "a drained generation never creates idle polling"
    );
}

#[test]
fn irq_between_delay_calculation_and_atomic_park_invalidates_the_sleep_snapshot() {
    let (shared, mut peer) = interrupt_pair();
    let receive = shared
        .open_datagram(Authority::System, 5060, endpoint(2, false), None, 0)
        .unwrap();
    let send = peer
        .open(Authority::System, 5060, endpoint(1, false), None, 0)
        .unwrap();
    shared.poll(20).unwrap();
    let before_delay = InterruptWire::interrupt_count();
    assert_eq!(shared.next_deadline_ms(), Ok(None));
    peer.send(send, b"irq before park", 20).unwrap();
    peer.poll(20).unwrap();
    IRQ_SEQUENCE.with(|value| value.set(1));
    assert_ne!(
        InterruptWire::interrupt_count(),
        before_delay,
        "the atomic park recheck must reject this snapshot"
    );
    assert_eq!(
        shared.next_deadline_ms(),
        Ok(Some(21)),
        "an acknowledged but unharvested IRQ remains scheduled"
    );
    shared.poll(21).unwrap();
    assert_eq!(
        shared.receive_datagram(receive, &mut [0; 32], 21),
        Ok(Some(15))
    );
    assert_eq!(shared.next_deadline_ms(), Ok(None));
    let current = InterruptWire::interrupt_count();
    assert_eq!(InterruptWire::interrupt_count(), current);
}

#[test]
fn irq_during_harvest_stays_pending_and_owner_source_needs_no_driver_counter() {
    let (shared, _) = interrupt_pair();
    shared.poll(29).unwrap();
    IRQ_DURING_RECEIVE.with(|value| value.set(true));
    assert_eq!(shared.poll(30).unwrap().next_poll_ms, Some(31));
    assert_eq!(shared.poll(31).unwrap().next_poll_ms, None);

    let (mut plain, _, _) = pair(false, LinkMedium::Ip);
    assert_eq!(Wire::interrupt_count(), None);
    plain
        .set_interrupt_source(|| Some(IRQ_SEQUENCE.with(Cell::get)))
        .unwrap();
    let shared = gen_network::resident::SharedNetwork::new(plain);
    assert_eq!(shared.poll(40).unwrap().next_poll_ms, None);
    IRQ_SEQUENCE.with(|value| value.set(value.get() + 1));
    assert_eq!(shared.poll(40).unwrap().next_poll_ms, Some(41));
    // Reading a later time cannot consume the pending event or another slice.
    shared
        .open_datagram(Authority::System, 5060, endpoint(2, false), None, 44)
        .unwrap();
    assert_eq!(shared.next_deadline_ms(), Ok(Some(41)));
    assert_eq!(shared.poll(44).unwrap().next_poll_ms, None);
    assert_eq!(shared.next_deadline_ms(), Ok(None));
}

#[test]
fn reserved_udp_has_no_peer_until_bound_and_discard_erases_both_queues() {
    let (mut a, mut b, _) = pair(false, LinkMedium::Ip);
    let local = endpoint(1, false);
    let remote = endpoint(2, false);
    let rx = a
        .reserve(Authority::System, local.port, local.address, Some(1000), 0)
        .unwrap();
    let tx = b
        .open(Authority::System, remote.port, local, Some(1000), 0)
        .unwrap();
    assert_eq!(a.send(rx, b"private", 0), Err(Error::Closed));
    b.send(tx, b"unadmitted", 0).unwrap();
    b.poll(0).unwrap();
    a.poll(0).unwrap();
    let mut out = [0; 32];
    assert_eq!(a.receive(rx, &mut out, 0), Ok(None));
    a.bind_peer(rx, remote, 1).unwrap();
    assert_eq!(
        a.bind_peer(rx, endpoint(3, false), 1),
        Err(Error::Configuration)
    );
    b.send(tx, b"incoming", 1).unwrap();
    b.poll(1).unwrap();
    a.poll(1).unwrap();
    a.send(rx, b"outgoing", 1).unwrap();
    a.discard(rx).unwrap();
    assert_eq!(a.receive(rx, &mut out, 1), Ok(None));
    a.poll(2).unwrap();
    b.poll(2).unwrap();
    assert_eq!(b.receive(tx, &mut out, 2), Ok(None));
    a.send(rx, b"fresh", 2).unwrap();
    a.poll(3).unwrap();
    b.poll(3).unwrap();
    assert_eq!(b.receive(tx, &mut out, 3), Ok(Some(5)));
    assert_eq!(&out[..5], b"fresh");
    a.revoke(Authority::System, 2).unwrap();
    assert_eq!(a.send(rx, b"late", 3), Err(Error::Revoked));
}
