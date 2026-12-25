#![cfg(feature = "network")]

use gen_hal::services::{DeviceError, NetworkDevice};
use gen_ims::{
    datagram::Exchange,
    sip::{Message, Method},
    transaction::{Action, Key, State},
};
use gen_network::resident::{
    Address, Authority, Configuration, DATAGRAM_BYTES, DatagramOwner, Endpoint, Epochs, LinkMedium,
};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

struct Bus {
    packets: [VecDeque<Vec<u8>>; 2],
    transmitted: usize,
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
        Ok(true)
    }
    fn transmit(&mut self, packet: &[u8]) -> Result<(), DeviceError> {
        let mut bus = self.bus.borrow_mut();
        bus.packets[1 - self.side].push_back(packet.to_vec());
        bus.transmitted += 1;
        Ok(())
    }
    fn receive(&mut self, out: &mut [u8]) -> Result<Option<usize>, DeviceError> {
        match self.bus.borrow_mut().packets[self.side].pop_front() {
            Some(packet) => {
                out[..packet.len()].copy_from_slice(&packet);
                Ok(Some(packet.len()))
            }
            None => Ok(None),
        }
    }
}
fn address(side: u8, ipv6: bool) -> Address {
    if ipv6 {
        Address::V6([0xfd, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, side])
    } else {
        Address::V4([192, 0, 2, side])
    }
}
fn pair(ipv6: bool) -> (DatagramOwner<Wire>, DatagramOwner<Wire>) {
    let bus = Rc::new(RefCell::new(Bus {
        packets: [VecDeque::new(), VecDeque::new()],
        transmitted: 0,
    }));
    let make = |side: usize| {
        let host = side as u8 + 1;
        DatagramOwner::new(
            Wire {
                bus: bus.clone(),
                side,
            },
            Configuration {
                medium: LinkMedium::Ip,
                ipv4: (!ipv6).then_some(([192, 0, 2, host], 24)),
                ipv6: ipv6.then_some(([0xfd, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, host], 64)),
                gateway4: None,
                gateway6: None,
            },
            Epochs {
                application: 1,
                system: 1,
            },
            0,
            host as u64,
        )
        .unwrap()
    };
    (make(0), make(1))
}

const REQUEST: &[u8] = b"REGISTER sip:ims.example SIP/2.0\r\nVia: SIP/2.0/UDP ogen.invalid;branch=z9hG4bK-test\r\nCall-ID: test@ogen.invalid\r\nCSeq: 1 REGISTER\r\nFrom: <sip:test@ims.example>;tag=1\r\nTo: <sip:test@ims.example>\r\nContent-Length: 0\r\n\r\n";
const RESPONSE: &[u8] = b"SIP/2.0 401 Unauthorized\r\nVia: SIP/2.0/UDP ogen.invalid;branch=z9hG4bK-test\r\nCall-ID: test@ogen.invalid\r\nCSeq: 1 REGISTER\r\nWWW-Authenticate: Digest realm=\"ims.example\",nonce=\"test-only\"\r\nContent-Length: 0\r\n\r\n";

#[test]
fn real_udp_exchange_carries_sip_and_preserves_system_authority_on_lock() {
    for ipv6 in [false, true] {
        let (mut client, mut peer) = pair(ipv6);
        let channel = client
            .open(
                Authority::System,
                5060,
                Endpoint {
                    address: address(2, ipv6),
                    port: 5060,
                },
                None,
                0,
            )
            .unwrap();
        let peer_channel = peer
            .open(
                Authority::System,
                5060,
                Endpoint {
                    address: address(1, ipv6),
                    port: 5060,
                },
                None,
                0,
            )
            .unwrap();
        let key = Key::new("z9hG4bK-test", "test@ogen.invalid", 1, Method::Register).unwrap();
        let mut exchange = Exchange::send(&mut client, channel, 22, key, REQUEST, 0).unwrap();
        client.revoke(Authority::Application, 2).unwrap();
        let mut incoming = [0; DATAGRAM_BYTES];
        for now in 0..4 {
            client.poll(now).unwrap();
            peer.poll(now).unwrap();
        }
        let len = peer
            .receive(peer_channel, &mut incoming, 4)
            .unwrap()
            .unwrap();
        assert_eq!(&incoming[..len], REQUEST);
        assert_eq!(
            Message::datagram(&incoming[..len]).unwrap().cseq(),
            Ok((1, Method::Register))
        );
        peer.send(peer_channel, RESPONSE, 4).unwrap();
        for now in 4..8 {
            peer.poll(now).unwrap();
            client.poll(now).unwrap();
        }
        assert_eq!(
            exchange.poll(&mut client, 22, 8, &mut incoming),
            Ok(Action::Final { status: 401 })
        );
        assert_eq!(exchange.state(), State::Completed);
        assert!(incoming[..RESPONSE.len()].iter().all(|&b| b == 0));
    }
}

#[test]
fn lost_response_retransmits_identical_request_and_revocation_is_unknown() {
    let (mut client, mut peer) = pair(false);
    let channel = client
        .open(
            Authority::System,
            5060,
            Endpoint {
                address: address(2, false),
                port: 5060,
            },
            None,
            0,
        )
        .unwrap();
    let peer_channel = peer
        .open(
            Authority::System,
            5060,
            Endpoint {
                address: address(1, false),
                port: 5060,
            },
            None,
            0,
        )
        .unwrap();
    let key = Key::new("z9hG4bK-test", "test@ogen.invalid", 1, Method::Register).unwrap();
    let mut exchange = Exchange::send(&mut client, channel, 22, key, REQUEST, 0).unwrap();
    let mut incoming = [0; DATAGRAM_BYTES];
    client.poll(0).unwrap();
    peer.poll(0).unwrap();
    let first = peer
        .receive(peer_channel, &mut incoming, 1)
        .unwrap()
        .unwrap();
    assert_eq!(&incoming[..first], REQUEST);
    assert_eq!(
        exchange.poll(&mut client, 22, 500, &mut incoming),
        Ok(Action::Retransmit)
    );
    client.poll(500).unwrap();
    peer.poll(500).unwrap();
    let second = peer
        .receive(peer_channel, &mut incoming, 501)
        .unwrap()
        .unwrap();
    assert_eq!(&incoming[..second], REQUEST);
    client.revoke(Authority::System, 2).unwrap();
    assert_eq!(
        exchange.poll(&mut client, 22, 502, &mut incoming),
        Ok(Action::OutcomeUnknown)
    );
    assert_eq!(exchange.state(), State::Terminated);
}

#[test]
fn malformed_response_cannot_starve_transaction_timeout() {
    let (mut client, mut peer) = pair(false);
    let channel = client
        .open(
            Authority::System,
            5060,
            Endpoint {
                address: address(2, false),
                port: 5060,
            },
            None,
            0,
        )
        .unwrap();
    let peer_channel = peer
        .open(
            Authority::System,
            5060,
            Endpoint {
                address: address(1, false),
                port: 5060,
            },
            None,
            0,
        )
        .unwrap();
    let key = Key::new("z9hG4bK-test", "test@ogen.invalid", 1, Method::Register).unwrap();
    let mut exchange = Exchange::send(&mut client, channel, 22, key, REQUEST, 0).unwrap();
    client.poll(0).unwrap();
    peer.poll(0).unwrap();
    peer.send(peer_channel, b"not sip", 32_000).unwrap();
    peer.poll(32_000).unwrap();
    client.poll(32_000).unwrap();
    let mut scratch = [0; DATAGRAM_BYTES];
    assert_eq!(
        exchange.poll(&mut client, 22, 32_000, &mut scratch),
        Ok(Action::OutcomeUnknown)
    );
    assert_eq!(exchange.state(), State::Terminated);
    assert!(exchange.signaling_fault().is_some());
    assert!(scratch.iter().all(|b| *b == 0));
}
