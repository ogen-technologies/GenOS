#![cfg(feature = "network")]
use gen_hal::services::{DeviceError, EntropySource, NetworkDevice};
use gen_ims::{
    host::{Bearer, HostBackend, Profile, contracts::*},
    security::ServerList,
    sip::{Message, Transport},
};
use gen_network::resident::{Configuration, LinkMedium};
use gen_telephony::{Error, service::*};
use std::{
    cell::RefCell,
    collections::VecDeque,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    rc::Rc,
};
use zeroize::Zeroizing;
#[derive(Default)]
struct Bus {
    rx: VecDeque<Vec<u8>>,
    tx: VecDeque<Vec<u8>>,
}
#[derive(Clone)]
struct Wire(Rc<RefCell<Bus>>);
impl NetworkDevice for Wire {
    fn address(&self) -> [u8; 6] {
        [2, 0, 0, 0, 0, 1]
    }
    fn transmit(&mut self, b: &[u8]) -> Result<(), DeviceError> {
        self.0.borrow_mut().tx.push_back(b.to_vec());
        Ok(())
    }
    fn receive(&mut self, b: &mut [u8]) -> Result<Option<usize>, DeviceError> {
        let Some(p) = self.0.borrow_mut().rx.pop_front() else {
            return Ok(None);
        };
        b[..p.len()].copy_from_slice(&p);
        Ok(Some(p.len()))
    }
}
struct Entropy(u8);
impl EntropySource for Entropy {
    fn fill(&mut self, b: &mut [u8]) -> Result<(), DeviceError> {
        self.0 += 1;
        for (i, v) in b.iter_mut().enumerate() {
            *v = self.0.wrapping_mul(16).wrapping_add(i as u8);
        }
        Ok(())
    }
}
struct Sim {
    pending: Option<CardTicket>,
    state: Rc<RefCell<(usize, bool, bool)>>,
}
impl Uicc for Sim {
    fn begin(&mut self, t: CardTicket, a: &gen_telephony::uicc::Apdu, _: u64) -> Result<(), Error> {
        assert_eq!(&a.as_bytes()[..5], &[0, 0x88, 0, 0x81, 34]);
        let mut rand = (0u8..16).collect::<Vec<_>>();
        if self.state.borrow().0 > 0 {
            rand[0] = 1;
        }
        assert_eq!(&a.as_bytes()[6..22], &rand);
        self.state.borrow_mut().0 += 1;
        self.pending = Some(t);
        Ok(())
    }
    fn poll(&mut self, out: &mut [u8]) -> Result<Option<CardReply>, Error> {
        let Some(mut ticket) = self.pending.take() else {
            return Ok(None);
        };
        if self.state.borrow().1 {
            ticket.card.card_epoch += 1;
        }
        if self.state.borrow().2 {
            self.state.borrow_mut().2 = false;
            let mut p = vec![0xdc, 14];
            p.extend(0xa0..0xae);
            p.extend([0x90, 0]);
            out[..p.len()].copy_from_slice(&p);
            return Ok(Some(CardReply {
                ticket,
                length: p.len(),
            }));
        }
        let mut p = vec![0xdb, 8];
        p.extend(0xa0..0xa8);
        p.push(16);
        let offset = if self.state.borrow().0 > 1 { 32 } else { 0 };
        p.extend(offset..offset + 16);
        p.push(16);
        p.extend(offset + 16..offset + 32);
        p.extend([0x90, 0]);
        out[..p.len()].copy_from_slice(&p);
        Ok(Some(CardReply {
            ticket,
            length: p.len(),
        }))
    }
    fn cancel(&mut self, _: CardTicket) {
        self.pending = None;
    }
    fn revoke(&mut self, _: u64) -> Result<(), Error> {
        self.pending = None;
        Ok(())
    }
}
struct Access {
    wire: Wire,
    event: Option<AccessEvent<Wire>>,
    v6: bool,
}
fn ip(host: u8, v6: bool) -> IpAddr {
    if v6 {
        IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, u16::from(host)))
    } else {
        IpAddr::V4(Ipv4Addr::new(192, 0, 2, host))
    }
}
impl Pdp for Access {
    type Device = Wire;
    fn submit(&mut self, c: Command) -> Result<(), Error> {
        let config = Configuration {
            medium: LinkMedium::Ip,
            ipv4: (!self.v6).then_some(([192, 0, 2, 1], 24)),
            ipv6: match ip(1, self.v6) {
                IpAddr::V6(a) => Some((a.octets(), 64)),
                _ => None,
            },
            gateway4: None,
            gateway6: None,
        };
        self.event = Some(AccessEvent::Ready {
            ticket: c.ticket,
            observation: Observation {
                card: Card {
                    subscription: c.ticket.subscription,
                    modem_epoch: 5,
                    card_epoch: 9,
                    channel: 0,
                },
                kind: SimKind::Physical { slot: 0 },
                sim: SimState::Ready,
                radio_enabled: true,
                roaming: false,
                identity: SubscriptionIdentity {
                    stable_sim: [1; 32],
                    modem_identity: [2; 32],
                },
            },
            bearer: Bearer::new(
                self.wire.clone(),
                config,
                ip(1, self.v6),
                ip(2, self.v6),
                5060,
                5,
                0,
                120_000,
                1500,
                1,
            )?,
        });
        Ok(())
    }
    fn poll(&mut self) -> Option<AccessEvent<Wire>> {
        self.event.take()
    }
    fn revoke(&mut self, _: u64) -> Result<(), Error> {
        self.event = None;
        Ok(())
    }
    fn set_time(&mut self, _: u64) {}
    fn next_deadline_ms(&self) -> Option<u64> {
        None
    }
    fn observed_kind(&mut self) -> Result<SimKind, Error> {
        Ok(SimKind::Physical { slot: 0 })
    }
    fn bind_subscription(&mut self, _: SimKind, _: SubscriptionId, _: u64) -> Result<(), Error> {
        Ok(())
    }
}
type Host<M = UnavailableMedia> = HostBackend<Sim, Access, Entropy, M>;
type SimStateFixture = Rc<RefCell<(usize, bool, bool)>>;
fn setup(v6: bool) -> (Host, Wire, SimStateFixture) {
    setup_media(v6, UnavailableMedia)
}
fn setup_media<M: NetworkMedia<Wire>>(v6: bool, media: M) -> (Host<M>, Wire, SimStateFixture) {
    setup_transport(v6, media, Transport::Datagram)
}
fn setup_transport<M: NetworkMedia<Wire>>(
    v6: bool,
    media: M,
    transport: Transport,
) -> (Host<M>, Wire, SimStateFixture) {
    let wire = Wire(Rc::new(RefCell::new(Bus::default())));
    let state = Rc::new(RefCell::new((0, false, false)));
    let profile = Profile::new(
        "sip:ims.example",
        "alice@ims.example",
        "sip:alice@ims.example",
        "ims.example",
        transport,
        60,
    )
    .unwrap();
    let profile = if transport == Transport::Datagram {
        profile
            .with_sms(
                gen_ims::host::sms::Configuration::new(
                    "+12345678901",
                    "sip:smsc@ims.example",
                    "sip:gw@ims.example",
                )
                .unwrap(),
            )
            .unwrap()
    } else {
        profile
    };
    let host = HostBackend::with_media(
        profile,
        Sim {
            pending: None,
            state: state.clone(),
        },
        Access {
            wire: wire.clone(),
            event: None,
            v6,
        },
        Entropy(0),
        5,
        media,
    )
    .unwrap();
    (host, wire, state)
}
fn ticket() -> Ticket {
    Ticket {
        operation: OperationId::from_raw(1).unwrap(),
        subscription: SubscriptionId::from_raw(1).unwrap(),
        modem_epoch: 5,
    }
}
fn checksum(b: &[u8]) -> u16 {
    let mut s = 0u32;
    for c in b.chunks(2) {
        s += (u32::from(c[0]) << 8) | u32::from(*c.get(1).unwrap_or(&0));
    }
    while s > 65535 {
        s = (s & 65535) + (s >> 16);
    }
    !(s as u16)
}
fn udp(src: u16, dst: u16, data: &[u8], v6: bool) -> Vec<u8> {
    let mut b = vec![];
    b.extend(src.to_be_bytes());
    b.extend(dst.to_be_bytes());
    b.extend(((data.len() + 8) as u16).to_be_bytes());
    b.extend([0, 0]);
    b.extend(data);
    if v6 {
        let mut pseudo = vec![];
        if let IpAddr::V6(a) = ip(2, true) {
            pseudo.extend(a.octets());
        }
        if let IpAddr::V6(a) = ip(1, true) {
            pseudo.extend(a.octets());
        }
        pseudo.extend((b.len() as u32).to_be_bytes());
        pseudo.extend([0, 0, 0, 17]);
        pseudo.extend(&b);
        let s = checksum(&pseudo);
        b[6..8].copy_from_slice(&s.to_be_bytes());
    }
    b
}
fn frame(protocol: u8, payload: &[u8], v6: bool) -> Vec<u8> {
    let mut b = if v6 {
        let mut b = vec![0; 40];
        b[0] = 0x60;
        b[4..6].copy_from_slice(&(payload.len() as u16).to_be_bytes());
        b[6] = protocol;
        b[7] = 64;
        if let IpAddr::V6(a) = ip(2, true) {
            b[8..24].copy_from_slice(&a.octets());
        }
        if let IpAddr::V6(a) = ip(1, true) {
            b[24..40].copy_from_slice(&a.octets());
        }
        b
    } else {
        let mut b = vec![0; 20];
        b[0] = 0x45;
        b[2..4].copy_from_slice(&((20 + payload.len()) as u16).to_be_bytes());
        b[8] = 64;
        b[9] = protocol;
        b[12..16].copy_from_slice(&[192, 0, 2, 2]);
        b[16..20].copy_from_slice(&[192, 0, 2, 1]);
        let s = checksum(&b);
        b[10..12].copy_from_slice(&s.to_be_bytes());
        b
    };
    b.extend(payload);
    b
}
fn progress<M: NetworkMedia<Wire>>(h: &mut Host<M>, n: u64) -> Vec<Event> {
    h.set_time(n * 1000);
    std::iter::from_fn(|| h.poll()).take(8).collect()
}
fn next_packet(w: &Wire) -> Vec<u8> {
    w.0.borrow_mut()
        .tx
        .pop_front()
        .expect("actual network transmitted packet")
}
fn response(request: &Message<'_>, status: &str, extra: &str) -> String {
    format!(
        "SIP/2.0 {status}\r\nVia: {}\r\nCall-ID: {}\r\nCSeq: {}\r\n{extra}Content-Length: 0\r\n\r\n",
        request.header("Via").unwrap().unwrap(),
        request.header("Call-ID").unwrap().unwrap(),
        request.header("CSeq").unwrap().unwrap()
    )
}
fn challenged(v6: bool, stale: bool) -> (Host, Wire, gen_ims::security::Parameters) {
    prepare(v6, stale, false)
}
fn prepare(v6: bool, stale: bool, resync: bool) -> (Host, Wire, gen_ims::security::Parameters) {
    prepare_media(v6, stale, resync, UnavailableMedia)
}
fn prepare_media<M: NetworkMedia<Wire>>(
    v6: bool,
    stale: bool,
    resync: bool,
    media: M,
) -> (Host<M>, Wire, gen_ims::security::Parameters) {
    let (mut h, w, sim) = setup_media(v6, media);
    sim.borrow_mut().1 = stale;
    sim.borrow_mut().2 = resync;
    h.submit(Command {
        ticket: ticket(),
        kind: CommandKind::Query,
    })
    .unwrap();
    let _ = progress(&mut h, 0);
    let initial = next_packet(&w);
    let off = if v6 { 40 } else { 20 };
    assert_eq!(initial[if v6 { 6 } else { 9 }], 17);
    let message = Message::datagram(&initial[off + 8..]).unwrap();
    let offer = ServerList::parse(message.header("Security-Client").unwrap().unwrap())
        .unwrap()
        .select()
        .unwrap()
        .parameters
        .unwrap();
    let response = response(
        &message,
        "401 Unauthorized",
        "WWW-Authenticate: Digest realm=\"ims.example\",nonce=\"AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=\",algorithm=AKAv1-MD5,qop=\"auth\"\r\nSecurity-Server: ipsec-3gpp;alg=null;ealg=aes-gcm-us;spi-c=2049;spi-s=2050;port-c=50000;port-s=50001\r\n",
    );
    w.0.borrow_mut().rx.push_back(frame(
        17,
        &udp(5060, offer.ports.client, response.as_bytes(), v6),
        v6,
    ));
    let events = progress(&mut h, 1);
    assert!(events.iter().all(|e| !matches!(
        e,
        Event::Registration {
            state: Registration::Home,
            ..
        }
    )));
    assert_eq!(sim.borrow().0, 1);
    (h, w, offer)
}
fn association(spi: u32) -> gen_ipsec::Configuration {
    gen_ipsec::Configuration {
        spi,
        generation: 5,
        expires_at_ms: 120_000,
        max_packets: 100,
        max_bytes: 100_000,
    }
}
#[test]
fn backend_register_crosses_uicc_real_udp_esp_and_mutual_proof() {
    for v6 in [false, true] {
        let (mut h, w, offer) = challenged(v6, false);
        let _ = progress(&mut h, 2);
        let protected = next_packet(&w);
        let off = if v6 { 40 } else { 20 };
        assert_eq!(protected[if v6 { 6 } else { 9 }], 50);
        // Independent KDF/vector suite establishes the fixed salt/key below.
        let key = Zeroizing::new(core::array::from_fn(|i| i as u8));
        let mut inbound =
            gen_ipsec::Inbound::new(association(2050), key, [0x99, 0xca, 0x23, 0x18], 0).unwrap();
        let mut scratch = [0; 1500];
        let packet = inbound.open(5, 2, &protected[off..], &mut scratch).unwrap();
        let message = Message::datagram(&packet.payload[8..]).unwrap();
        assert!(
            message
                .header("Authorization")
                .unwrap()
                .unwrap()
                .contains("cnonce=\"505152535455565758595a5b5c5d5e5f\"")
        );
        let contact = message.header("Contact").unwrap().unwrap();
        // Python hashlib independent RFC3310 MD5 proof, fixed RES a0..a7.
        let extra = format!(
            "Contact: {contact};expires=60\r\nAuthentication-Info: rspauth=\"b6ae9a9975605d70710431391b72f9ba\",cnonce=\"505152535455565758595a5b5c5d5e5f\",nc=00000001,qop=auth\r\n"
        );
        let ok = response(&message, "200 OK", &extra);
        let mut outbound = gen_ipsec::Outbound::new(
            association(offer.spi_client),
            Zeroizing::new(core::array::from_fn(|i| i as u8)),
            [0x99, 0xca, 0x23, 0x1b],
            0,
        )
        .unwrap();
        let mut sealed = [0; 1500];
        let n = outbound
            .seal(
                5,
                3,
                17,
                &udp(50001, offer.ports.client, ok.as_bytes(), v6),
                &mut sealed,
            )
            .unwrap();
        let accepted_frame = frame(50, &sealed[..n], v6);
        w.0.borrow_mut().rx.push_back(accepted_frame.clone());
        let events = progress(&mut h, 3);
        assert!(
            events.iter().any(|e| matches!(
                e,
                Event::Registration {
                    state: Registration::Home,
                    ..
                }
            )),
            "failure {:?} events {:?}",
            h.last_failure(),
            events
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Completed { result: Ok(()), .. }))
        );
        let caps = h.discover_subscriptions().unwrap()[0].unwrap().capabilities;
        assert!(caps.ims);
        assert!(!caps.voice && caps.sms && !caps.hold && !caps.emergency);
        // Exact replay cannot publish a second registration or re-complete command.
        w.0.borrow_mut().rx.push_back(accepted_frame.clone());
        assert!(progress(&mut h, 4).is_empty());
        // Renewal is first sent over the old active ESP association, never a
        // second clear bootstrap. A fresh card result rotates both SA keys.
        assert!(progress(&mut h, 48_003).is_empty());
        assert!(progress(&mut h, 48_004).is_empty());
        let refresh = next_packet(&w);
        assert_eq!(refresh[if v6 { 6 } else { 9 }], 50);
        let plain = inbound
            .open(5, 48_004, &refresh[off..], &mut scratch)
            .unwrap();
        let request = Message::datagram(&plain.payload[8..]).unwrap();
        let next_offer = ServerList::parse(request.header("Security-Client").unwrap().unwrap())
            .unwrap()
            .select()
            .unwrap()
            .parameters
            .unwrap();
        assert_eq!(offer.ports, next_offer.ports);
        assert_ne!(offer.spi_client, next_offer.spi_client);
        let challenge = response(
            &request,
            "401 Unauthorized",
            "WWW-Authenticate: Digest realm=\"ims.example\",nonce=\"AQECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=\",algorithm=AKAv1-MD5,qop=\"auth\"\r\nSecurity-Server: ipsec-3gpp;alg=null;ealg=aes-gcm-us;spi-c=2051;spi-s=2052;port-c=50002;port-s=50003\r\n",
        );
        let n = outbound
            .seal(
                5,
                48_005,
                17,
                &udp(50001, offer.ports.client, challenge.as_bytes(), v6),
                &mut sealed,
            )
            .unwrap();
        w.0.borrow_mut().rx.push_back(frame(50, &sealed[..n], v6));
        assert!(progress(&mut h, 48_005).is_empty());
        assert!(progress(&mut h, 48_006).is_empty());
        let refresh = next_packet(&w);
        assert_eq!(refresh[if v6 { 6 } else { 9 }], 50);
        let mut new_in = gen_ipsec::Inbound::new(
            association(2052),
            Zeroizing::new(core::array::from_fn(|i| i as u8 + 32)),
            [0x32, 0xfd, 0x8e, 0xd3],
            0,
        )
        .unwrap();
        let plain = new_in
            .open(5, 48_006, &refresh[off..], &mut scratch)
            .unwrap();
        let request = Message::datagram(&plain.payload[8..]).unwrap();
        let contact = request.header("Contact").unwrap().unwrap();
        let extra = format!(
            "Contact: {contact};expires=60\r\nAuthentication-Info: rspauth=\"25312dde3894ea24fcedca5714fcbb04\",cnonce=\"909192939495969798999a9b9c9d9e9f\",nc=00000001,qop=auth\r\n"
        );
        let ok = response(&request, "200 OK", &extra);
        let mut new_out = gen_ipsec::Outbound::new(
            association(next_offer.spi_client),
            Zeroizing::new(core::array::from_fn(|i| i as u8 + 32)),
            [0x32, 0xfd, 0x8e, 0xd0],
            0,
        )
        .unwrap();
        let n = new_out
            .seal(
                5,
                48_007,
                17,
                &udp(50003, offer.ports.client, ok.as_bytes(), v6),
                &mut sealed,
            )
            .unwrap();
        w.0.borrow_mut().rx.push_back(frame(50, &sealed[..n], v6));
        let events = progress(&mut h, 48_007);
        assert!(
            events.iter().any(|e| matches!(
                e,
                Event::Registration {
                    state: Registration::Home,
                    ..
                }
            )),
            "refresh failure {:?}",
            h.last_failure()
        );
        assert!(!events.iter().any(|e| matches!(e, Event::Completed { .. })));
        h.revoke(6).unwrap();
        w.0.borrow_mut().rx.push_back(accepted_frame);
        assert!(progress(&mut h, 48_008).is_empty());
        assert!(w.0.borrow().tx.is_empty());
    }
}
#[test]
fn stale_card_reply_never_installs_keys_or_emits_protected_request() {
    let (mut h, w, _) = challenged(false, true);
    let _ = progress(&mut h, 2);
    assert_eq!(h.last_failure(), Some(Error::Stale));
    assert!(w.0.borrow().tx.is_empty());
}
#[test]
fn unsupported_voice_never_reaches_pdp_or_wire() {
    let (mut h, w, _) = setup(false);
    assert_eq!(
        h.submit(Command {
            ticket: ticket(),
            kind: CommandKind::Dial {
                call: CallId::from_raw(1).unwrap(),
                number: DialNumber::new("123").unwrap(),
                emergency: false
            }
        }),
        Err(Error::Unsupported)
    );
    assert!(w.0.borrow().tx.is_empty());
}

#[test]
fn auts_is_sent_without_keys_and_does_not_admit_plain_success() {
    let (mut h, w, offer) = prepare(false, false, true);
    assert!(progress(&mut h, 2).is_empty());
    let resync = next_packet(&w);
    assert_eq!(resync[9], 17);
    let request = Message::datagram(&resync[28..]).unwrap();
    let auth = request.header("Authorization").unwrap().unwrap();
    assert!(auth.contains("auts="));
    assert!(auth.contains("response=\"c0482fec18a8a38bb741198f75bc8622\""));
    let success = response(&request, "200 OK", "");
    w.0.borrow_mut().rx.push_back(frame(
        17,
        &udp(5060, offer.ports.client, success.as_bytes(), false),
        false,
    ));
    assert!(progress(&mut h, 3).is_empty());
    assert_eq!(h.last_failure(), None);
    let challenge = response(
        &request,
        "401 Unauthorized",
        "WWW-Authenticate: Digest realm=\"ims.example\",nonce=\"AQECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=\",algorithm=AKAv1-MD5,qop=\"auth\"\r\nSecurity-Server: ipsec-3gpp;alg=null;ealg=aes-gcm-us;spi-c=2051;spi-s=2052;port-c=50002;port-s=50003\r\n",
    );
    w.0.borrow_mut().rx.push_back(frame(
        17,
        &udp(5060, offer.ports.client, challenge.as_bytes(), false),
        false,
    ));
    assert!(progress(&mut h, 4).is_empty());
    assert!(progress(&mut h, 5).is_empty());
    let protected = next_packet(&w);
    assert_eq!(protected[9], 50);
    assert_eq!(h.last_failure(), None);
}

#[derive(Default)]
struct MediaState {
    commands: Vec<(MediaTicket, MediaOperation)>,
    events: VecDeque<MediaEvent>,
    revokes: usize,
    access: Option<gen_ims::host::media::MediaAccess<Wire>>,
}
#[derive(Clone)]
struct Audio(Rc<RefCell<MediaState>>);
impl Media for Audio {
    fn capabilities(&self) -> MediaCapabilities {
        MediaCapabilities {
            generation: 77,
            formats: [
                Some(MediaFormat {
                    codec: Codec::Pcmu,
                    clock_hz: 8000,
                    payload: 0,
                    packet_ms: 20,
                }),
                None,
                None,
                None,
            ],
            telephone_events: Some(101),
            max_sessions: 1,
        }
    }
    fn submit(&mut self, t: MediaTicket, o: MediaOperation) -> Result<(), Error> {
        self.0.borrow_mut().commands.push((t, o));
        Ok(())
    }
    fn poll(&mut self) -> Option<MediaEvent> {
        self.0.borrow_mut().events.pop_front()
    }
    fn revoke(&mut self, _: u64) -> Result<(), Error> {
        let mut s = self.0.borrow_mut();
        s.revokes += 1;
        s.events.clear();
        Ok(())
    }
}
struct Peer {
    inbound: gen_ipsec::Inbound,
    outbound: gen_ipsec::Outbound,
    offer: gen_ims::security::Parameters,
    wire: Wire,
    now: u64,
}
impl Peer {
    fn request(&mut self) -> Vec<u8> {
        let p = next_packet(&self.wire);
        assert_eq!(p[9], 50);
        let mut out = [0; 1500];
        let data = self.inbound.open(5, self.now, &p[20..], &mut out).unwrap();
        data.payload[8..].to_vec()
    }
    fn send(&mut self, data: &[u8]) {
        let mut out = [0; 1500];
        let n = self
            .outbound
            .seal(
                5,
                self.now,
                17,
                &udp(50001, self.offer.ports.client, data, false),
                &mut out,
            )
            .unwrap();
        self.wire
            .0
            .borrow_mut()
            .rx
            .push_back(frame(50, &out[..n], false));
    }
    fn response(&mut self, request: &Message<'_>, status: &str, body: &str) {
        let content = if body.is_empty() {
            String::new()
        } else {
            "Content-Type: application/sdp\r\n".to_string()
        };
        let text = format!(
            "SIP/2.0 {status}\r\nVia: {}\r\nFrom: {}\r\nTo: {};tag=remote\r\nCall-ID: {}\r\nCSeq: {}\r\nContact: <sip:bob@192.0.2.2:50000>\r\n{content}Content-Length: {}\r\n\r\n{body}",
            request.header("Via").unwrap().unwrap(),
            request.header("From").unwrap().unwrap(),
            request
                .header("To")
                .unwrap()
                .unwrap()
                .split(";tag=")
                .next()
                .unwrap(),
            request.header("Call-ID").unwrap().unwrap(),
            request.header("CSeq").unwrap().unwrap(),
            body.len()
        );
        self.send(text.as_bytes());
    }
    fn advance<M: NetworkMedia<Wire>>(&mut self, h: &mut Host<M>) -> Vec<Event> {
        self.now += 1;
        let mut events = progress(h, self.now);
        events.extend(progress(h, self.now));
        events
    }
}
fn ready<M: NetworkMedia<Wire>>(media: M) -> (Host<M>, Peer) {
    let (mut h, w, offer) = prepare_media(false, false, false, media);
    let _ = progress(&mut h, 2);
    let mut p = Peer {
        inbound: gen_ipsec::Inbound::new(
            association(2050),
            Zeroizing::new(core::array::from_fn(|i| i as u8)),
            [0x99, 0xca, 0x23, 0x18],
            0,
        )
        .unwrap(),
        outbound: gen_ipsec::Outbound::new(
            association(offer.spi_client),
            Zeroizing::new(core::array::from_fn(|i| i as u8)),
            [0x99, 0xca, 0x23, 0x1b],
            0,
        )
        .unwrap(),
        wire: w,
        offer,
        now: 2,
    };
    let req = p.request();
    let m = Message::datagram(&req).unwrap();
    let extra = format!(
        "Contact: {};expires=60\r\nAuthentication-Info: rspauth=\"b6ae9a9975605d70710431391b72f9ba\",cnonce=\"505152535455565758595a5b5c5d5e5f\",nc=00000001,qop=auth\r\n",
        m.header("Contact").unwrap().unwrap()
    );
    p.send(response(&m, "200 OK", &extra).as_bytes());
    let events = p.advance(&mut h);
    assert!(events.iter().any(|e| matches!(
        e,
        Event::Registration {
            state: Registration::Home,
            ..
        }
    )));
    (h, p)
}
const AUDIO_SDP: &str = "v=0\r\no=- 123 1 IN IP4 192.0.2.2\r\ns=-\r\nc=IN IP4 192.0.2.2\r\nt=0 0\r\nm=audio 6000 RTP/AVP 0 101\r\na=rtpmap:0 PCMU/8000/1\r\na=rtpmap:101 telephone-event/8000/1\r\na=fmtp:101 0-15\r\na=ptime:20\r\na=sendrecv\r\n";
fn op(id: u64) -> Ticket {
    Ticket {
        operation: OperationId::from_raw(id).unwrap(),
        ..ticket()
    }
}
fn prepare_audio(audio: &Audio) {
    let (t, o) = *audio.0.borrow().commands.last().unwrap();
    assert!(matches!(o, MediaOperation::Prepare { .. }));
    audio.0.borrow_mut().events.push_back(MediaEvent::Prepared {
        ticket: t,
        local: gen_network::resident::Endpoint {
            address: gen_network::resident::Address::V4([192, 0, 2, 1]),
            port: 4002,
        },
    });
}
fn complete_audio(audio: &Audio) -> MediaOperation {
    let (t, o) = *audio.0.borrow().commands.last().unwrap();
    audio
        .0
        .borrow_mut()
        .events
        .push_back(MediaEvent::Completed {
            ticket: t,
            result: Ok(()),
        });
    o
}
#[test]
fn outgoing_call_ack_waits_for_actual_media_then_hold_resume_and_bye() {
    let audio = Audio(Rc::new(RefCell::new(MediaState::default())));
    let (mut h, mut peer) = ready(audio.clone());
    let call = CallId::from_raw(7).unwrap();
    h.submit(Command {
        ticket: op(2),
        kind: CommandKind::Dial {
            call,
            number: DialNumber::new("12345").unwrap(),
            emergency: false,
        },
    })
    .unwrap();
    assert!(peer.wire.0.borrow().tx.is_empty());
    prepare_audio(&audio);
    let mut events = peer.advance(&mut h);
    events.extend(peer.advance(&mut h));
    let invite = peer.request();
    let m = Message::datagram(&invite).unwrap();
    assert_eq!(m.cseq().unwrap().1, gen_ims::sip::Method::Invite);
    assert!(
        core::str::from_utf8(m.body)
            .unwrap()
            .contains("m=audio 4002")
    );
    peer.response(&m, "200 OK", AUDIO_SDP);
    events.extend(peer.advance(&mut h));
    events.extend(peer.advance(&mut h));
    let ack = peer.request();
    assert_eq!(
        Message::datagram(&ack).unwrap().cseq().unwrap().1,
        gen_ims::sip::Method::Ack
    );
    assert!(!events.iter().any(|e| matches!(
        e,
        Event::CallChanged {
            state: CallState::Active,
            ..
        }
    )));
    assert!(matches!(
        complete_audio(&audio),
        MediaOperation::Start { .. }
    ));
    let events = peer.advance(&mut h);
    assert!(events.iter().any(|e| matches!(
        e,
        Event::CallChanged {
            state: CallState::Active,
            ..
        }
    )));
    for (id, kind, held) in [
        (3, CommandKind::Hold(call), true),
        (4, CommandKind::Resume(call), false),
    ] {
        h.submit(Command {
            ticket: op(id),
            kind,
        })
        .unwrap();
        peer.advance(&mut h);
        let req = peer.request();
        let m = Message::datagram(&req).unwrap();
        assert_eq!(m.cseq().unwrap().1, gen_ims::sip::Method::Invite);
        let text = core::str::from_utf8(m.body).unwrap();
        assert!(text.contains(if held { "a=inactive" } else { "a=sendrecv" }));
        let answer = if held {
            AUDIO_SDP.replace("sendrecv", "inactive")
        } else {
            AUDIO_SDP.to_string()
        };
        peer.response(&m, "200 OK", &answer);
        peer.advance(&mut h);
        peer.advance(&mut h);
        let ack = peer.request();
        assert_eq!(
            Message::datagram(&ack).unwrap().cseq().unwrap().1,
            gen_ims::sip::Method::Ack
        );
        assert_eq!(complete_audio(&audio), MediaOperation::Hold(held));
        let events = peer.advance(&mut h);
        assert!(events.iter().any(|e|matches!(e,Event::CallChanged{state,..}if *state==if held{CallState::Held}else{CallState::Active})));
    }
    h.submit(Command {
        ticket: op(5),
        kind: CommandKind::Hangup(call),
    })
    .unwrap();
    assert!(audio.0.borrow().revokes > 0);
    peer.advance(&mut h);
    let bye = peer.request();
    let m = Message::datagram(&bye).unwrap();
    assert_eq!(m.cseq().unwrap().1, gen_ims::sip::Method::Bye);
    peer.response(&m, "200 OK", "");
    let events = peer.advance(&mut h);
    assert!(events.iter().any(|e| matches!(
        e,
        Event::CallChanged {
            state: CallState::Ended,
            ..
        }
    )));
    assert_eq!(h.last_failure(), None);
}

#[test]
fn late_invite_success_after_cancel_is_acked_then_bye_without_starting_audio() {
    let audio = Audio(Rc::new(RefCell::new(MediaState::default())));
    let (mut h, mut p) = ready(audio.clone());
    let call = CallId::from_raw(9).unwrap();
    h.submit(Command {
        ticket: op(2),
        kind: CommandKind::Dial {
            call,
            number: DialNumber::new("456").unwrap(),
            emergency: false,
        },
    })
    .unwrap();
    prepare_audio(&audio);
    p.advance(&mut h);
    p.advance(&mut h);
    let invite = p.request();
    let m = Message::datagram(&invite).unwrap();
    h.submit(Command {
        ticket: op(3),
        kind: CommandKind::Hangup(call),
    })
    .unwrap();
    assert!(audio.0.borrow().revokes > 0);
    p.response(&m, "200 OK", AUDIO_SDP);
    p.advance(&mut h);
    p.advance(&mut h);
    p.advance(&mut h);
    let ack = p.request();
    let bye = p.request();
    assert_eq!(
        Message::datagram(&ack).unwrap().cseq().unwrap().1,
        gen_ims::sip::Method::Ack
    );
    let m = Message::datagram(&bye).unwrap();
    assert_eq!(m.cseq().unwrap().1, gen_ims::sip::Method::Bye);
    assert!(
        !audio
            .0
            .borrow()
            .commands
            .iter()
            .any(|(_, o)| matches!(o, MediaOperation::Start { .. }))
    );
    p.response(&m, "200 OK", "");
    let events = p.advance(&mut h);
    assert!(
        events.iter().any(
            |e| matches!(e,Event::Completed{ticket,result:Ok(())}if ticket.operation.raw()==3)
        )
    );
    assert_eq!(h.last_failure(), None);
}
struct ServerPeer {
    input: gen_ipsec::Inbound,
    output: gen_ipsec::Outbound,
    port: u16,
}
impl ServerPeer {
    fn new(offer: gen_ims::security::Parameters) -> Self {
        Self {
            input: gen_ipsec::Inbound::new(
                association(2049),
                Zeroizing::new(core::array::from_fn(|i| i as u8)),
                [0x99, 0xca, 0x23, 0x1a],
                0,
            )
            .unwrap(),
            output: gen_ipsec::Outbound::new(
                association(offer.spi_server),
                Zeroizing::new(core::array::from_fn(|i| i as u8)),
                [0x99, 0xca, 0x23, 0x19],
                0,
            )
            .unwrap(),
            port: offer.ports.server,
        }
    }
    fn send(&mut self, p: &mut Peer, wire: &[u8]) {
        let mut out = [0; 1500];
        let n = self
            .output
            .seal(5, p.now, 17, &udp(50000, self.port, wire, false), &mut out)
            .unwrap();
        p.wire
            .0
            .borrow_mut()
            .rx
            .push_back(frame(50, &out[..n], false));
    }
    fn receive(&mut self, p: &mut Peer) -> Vec<u8> {
        let packet = next_packet(&p.wire);
        let mut out = [0; 1500];
        self.input
            .open(5, p.now, &packet[20..], &mut out)
            .unwrap()
            .payload[8..]
            .to_vec()
    }
}
#[test]
fn incoming_invite_answer_ack_media_and_remote_bye_are_one_call() {
    let audio = Audio(Rc::new(RefCell::new(MediaState::default())));
    let (mut h, mut p) = ready(audio.clone());
    let mut server = ServerPeer::new(p.offer);
    let target = format!("sip:ogen@192.0.2.1:{};transport=udp", p.offer.ports.server);
    let invite = format!(
        "INVITE {target} SIP/2.0\r\nVia: SIP/2.0/UDP 192.0.2.2:50000;branch=z9hG4bK-inbound\r\nFrom: <sip:bob@ims.example>;tag=peer\r\nTo: <sip:alice@ims.example>\r\nCall-ID: incoming-call\r\nCSeq: 1 INVITE\r\nContact: <sip:bob@192.0.2.2:50000>\r\nContent-Type: application/sdp\r\nContent-Length: {}\r\n\r\n{AUDIO_SDP}",
        AUDIO_SDP.len()
    );
    server.send(&mut p, invite.as_bytes());
    let events = p.advance(&mut h);
    let network = events
        .iter()
        .find_map(|e| {
            if let Event::IncomingCall { network_id, .. } = e {
                Some(*network_id)
            } else {
                None
            }
        })
        .expect("real inbound INVITE");
    let call = CallId::from_raw(11).unwrap();
    h.bind_call(call, network);
    p.advance(&mut h);
    let ringing = server.receive(&mut p);
    assert!(matches!(
        Message::datagram(&ringing).unwrap().start,
        gen_ims::sip::StartLine::Response { status: 180, .. }
    ));
    h.submit(Command {
        ticket: op(2),
        kind: CommandKind::Answer(call),
    })
    .unwrap();
    prepare_audio(&audio);
    p.advance(&mut h);
    p.advance(&mut h);
    let accepted = server.receive(&mut p);
    let accepted = Message::datagram(&accepted).unwrap();
    assert!(matches!(
        accepted.start,
        gen_ims::sip::StartLine::Response { status: 200, .. }
    ));
    let local = accepted.header("To").unwrap().unwrap();
    let ack = format!(
        "ACK {target} SIP/2.0\r\nVia: SIP/2.0/UDP 192.0.2.2:50000;branch=z9hG4bK-ack\r\nFrom: <sip:bob@ims.example>;tag=peer\r\nTo: {local}\r\nCall-ID: incoming-call\r\nCSeq: 1 ACK\r\nContent-Length: 0\r\n\r\n"
    );
    server.send(&mut p, ack.as_bytes());
    assert!(!p.advance(&mut h).iter().any(|e| matches!(
        e,
        Event::CallChanged {
            state: CallState::Active,
            ..
        }
    )));
    assert!(matches!(
        complete_audio(&audio),
        MediaOperation::Start { .. }
    ));
    assert!(p.advance(&mut h).iter().any(|e| matches!(
        e,
        Event::CallChanged {
            state: CallState::Active,
            ..
        }
    )));
    h.send_dtmf(op(3), call, 5, 120).unwrap();
    assert_eq!(
        complete_audio(&audio),
        MediaOperation::TelephoneEvent {
            event: 5,
            duration_ms: 120
        }
    );
    assert!(
        p.advance(&mut h).iter().any(
            |e| matches!(e,Event::Completed{ticket,result:Ok(())}if ticket.operation.raw()==3)
        )
    );
    let bye = ack
        .replace("ACK ", "BYE ")
        .replace("1 ACK", "2 BYE")
        .replace("z9hG4bK-ack", "z9hG4bK-bye");
    server.send(&mut p, bye.as_bytes());
    let events = p.advance(&mut h);
    assert!(events.iter().any(|e| matches!(
        e,
        Event::CallChanged {
            state: CallState::Ended,
            ..
        }
    )));
    p.advance(&mut h);
    let result = server.receive(&mut p);
    assert!(matches!(
        Message::datagram(&result).unwrap().start,
        gen_ims::sip::StartLine::Response { status: 200, .. }
    ));
    server.send(&mut p, bye.as_bytes());
    assert!(p.advance(&mut h).is_empty());
    p.advance(&mut h);
    let repeated = server.receive(&mut p);
    assert_eq!(result, repeated);
    assert_eq!(h.last_failure(), None);
}

impl NetworkMedia<Wire> for Audio {
    fn attach(&mut self, access: gen_ims::host::media::MediaAccess<Wire>) -> Result<(), Error> {
        self.0.borrow_mut().access = Some(access);
        Ok(())
    }
}

#[test]
fn rtp_uses_registered_resident_owner_with_exact_peer_payload_and_revocation() {
    use gen_media::voice::{PeerBinding as _, Transport as _};
    use gen_network::resident::{Address, Endpoint};
    let audio = Audio(Rc::new(RefCell::new(MediaState::default())));
    let state = audio.0.clone();
    let (mut host, mut peer) = ready(audio);
    let format = MediaFormat {
        codec: Codec::Pcmu,
        clock_hz: 8000,
        payload: 0,
        packet_ms: 20,
    };
    let mut rtp = state
        .borrow()
        .access
        .as_ref()
        .unwrap()
        .reserve(40000, format, Some(101))
        .unwrap();
    let packet = [0x80, 0, 0, 1, 0, 0, 0, 160, 1, 2, 3, 4, 42];
    assert!(rtp.send(&packet).is_err());
    rtp.bind_peer(Endpoint {
        address: Address::V4([192, 0, 2, 2]),
        port: 40002,
    })
    .unwrap();
    rtp.send(&packet).unwrap();
    peer.advance(&mut host);
    let sent = next_packet(&peer.wire);
    assert_eq!(sent[9], 17);
    assert_eq!(&sent[28..], &packet);
    // Matching address is insufficient: port, RTP syntax and payload all bind.
    let mut wrong = packet;
    wrong[1] = 9;
    peer.wire
        .0
        .borrow_mut()
        .rx
        .push_back(frame(17, &udp(40003, 40000, &packet, false), false));
    peer.wire
        .0
        .borrow_mut()
        .rx
        .push_back(frame(17, &udp(40002, 40000, &wrong, false), false));
    peer.wire
        .0
        .borrow_mut()
        .rx
        .push_back(frame(50, &packet, false));
    peer.advance(&mut host);
    let mut out = [0; 64];
    assert_eq!(rtp.receive(&mut out).unwrap(), None);
    peer.wire
        .0
        .borrow_mut()
        .rx
        .push_back(frame(17, &udp(40002, 40000, &packet, false), false));
    peer.advance(&mut host);
    assert_eq!(rtp.receive(&mut out).unwrap(), Some(packet.len()));
    assert_eq!(&out[..packet.len()], &packet);
    rtp.send(&packet).unwrap();
    rtp.revoke();
    peer.advance(&mut host);
    assert!(peer.wire.0.borrow().tx.is_empty());
    assert!(rtp.send(&packet).is_err());
    host.revoke(5).unwrap();
    assert!(
        state
            .borrow()
            .access
            .as_ref()
            .unwrap()
            .reserve(40004, format, None)
            .is_err()
    );
}

fn sms_request(p: &Peer, serial: u32, reply: Option<&str>, body: &[u8]) -> Vec<u8> {
    let target = format!("sip:ogen@192.0.2.1:{};transport=udp", p.offer.ports.server);
    let reply = reply.map_or(String::new(), |v| format!("In-Reply-To: {v}\r\n"));
    let mut r=format!("MESSAGE {target} SIP/2.0\r\nVia: SIP/2.0/UDP 192.0.2.2:50000;branch=z9hG4bK-message-{serial}\r\nFrom: <sip:gw@ims.example>;tag=peer\r\nTo: <sip:alice@ims.example>\r\nP-Asserted-Identity: <sip:gw@ims.example>\r\nCall-ID: message-{serial}\r\nCSeq: {serial} MESSAGE\r\n{reply}Content-Type: application/vnd.3gpp.sms\r\nContent-Transfer-Encoding: binary\r\nContent-Length: {}\r\n\r\n",body.len()).into_bytes();
    r.extend(body);
    r
}
#[test]
fn sms_submit_waits_for_correlated_relay_ack_not_sip_acceptance() {
    let (mut h, mut p) = ready(UnavailableMedia);
    let mut server = ServerPeer::new(p.offer);
    let tpdu = gen_telephony::sms::encode_submit(
        "+123",
        "Hello",
        gen_telephony::sms::SubmitOptions {
            reference: 19,
            request_status: true,
            concatenation: None,
        },
    )
    .unwrap();
    h.submit(Command {
        ticket: op(2),
        kind: CommandKind::SendSms {
            message: gen_telephony::MessageId::from_raw(2).unwrap(),
            tpdu,
        },
    })
    .unwrap();
    p.advance(&mut h);
    let bytes = p.request();
    let message = Message::datagram(&bytes).unwrap();
    assert_eq!(
        message.header("Content-Type").unwrap(),
        Some("application/vnd.3gpp.sms")
    );
    assert_eq!(&message.body[..4], &[0, 1, 0, 7]);
    let reference = message.body[1];
    let call_id = message.header("Call-ID").unwrap().unwrap().to_string();
    p.response(&message, "202 Accepted", "");
    let events = p.advance(&mut h);
    assert!(!events.iter().any(
        |e| matches!(e,Event::SmsAccepted{ticket,..}|Event::Completed{ticket,..}if ticket==&op(2))
    ));
    let wrong = sms_request(&p, 1, Some("forged-call"), &[3, reference]);
    server.send(&mut p, &wrong);
    p.advance(&mut h);
    p.advance(&mut h);
    assert!(matches!(
        Message::datagram(&server.receive(&mut p)).unwrap().start,
        gen_ims::sip::StartLine::Response { status: 488, .. }
    ));
    let ack = sms_request(&p, 2, Some(&call_id), &[3, reference]);
    server.send(&mut p, &ack);
    let events = p.advance(&mut h);
    assert!(events.contains(&Event::SmsAccepted {
        ticket: op(2),
        reference: 19
    }));
    p.advance(&mut h);
    assert!(matches!(
        Message::datagram(&server.receive(&mut p)).unwrap().start,
        gen_ims::sip::StartLine::Response { status: 200, .. }
    ));
    assert_eq!(h.last_failure(), None);
}
#[test]
fn incoming_sms_defers_rp_ack_until_durable_commit_and_lock_discards_uncommitted() {
    let (mut h, mut p) = ready(UnavailableMedia);
    let mut server = ServerPeer::new(p.offer);
    h.set_private_reception(true);
    // SMS-DELIVER: +123, GSM7 A, 2026-11-15 12:00:00 UTC, no UDH.
    let tpdu = [
        0, 3, 0x91, 0x21, 0xf3, 0, 0, 0x62, 0x11, 0x51, 0x21, 0, 0, 0, 1, 0x41,
    ];
    assert_eq!(
        gen_telephony::sms::decode_deliver(&tpdu)
            .unwrap()
            .text
            .as_str(),
        "A"
    );
    let mut rp = vec![1, 9, 3, 0x91, 0x21, 0xf3, 0, tpdu.len() as u8];
    rp.extend(tpdu);
    let request = sms_request(&p, 3, None, &rp);
    server.send(&mut p, &request);
    p.advance(&mut h);
    p.advance(&mut h);
    let response = server.receive(&mut p);
    assert!(matches!(
        Message::datagram(&response).unwrap().start,
        gen_ims::sip::StartLine::Response { status: 200, .. }
    ));
    let received = h.poll_received().expect("private receipt");
    assert_eq!(received.raw_tpdu.as_bytes(), &tpdu);
    assert!(h.poll_received().is_none());
    p.advance(&mut h);
    assert!(
        p.wire.0.borrow().tx.is_empty(),
        "no RP ACK before journal commit"
    );
    server.send(&mut p, &request);
    p.advance(&mut h);
    p.advance(&mut h);
    assert_eq!(server.receive(&mut p), response);
    assert!(h.poll_received().is_none());
    h.acknowledge_received(received.token).unwrap();
    p.advance(&mut h);
    p.advance(&mut h);
    let ack = p.request();
    let ack = Message::datagram(&ack).unwrap();
    assert_eq!(ack.body, &[2, 9]);
    assert_eq!(ack.header("In-Reply-To").unwrap(), Some("message-3"));
    p.response(&ack, "202 Accepted", "");
    p.advance(&mut h);
    rp[1] = 10;
    let other = sms_request(&p, 4, None, &rp);
    server.send(&mut p, &other);
    p.advance(&mut h);
    p.advance(&mut h);
    server.receive(&mut p);
    let pending = h.poll_received().unwrap();
    h.set_private_reception(false);
    assert_eq!(h.acknowledge_received(pending.token), Err(Error::Forbidden));
    p.advance(&mut h);
    p.advance(&mut h);
    let failure = p.request();
    let failure = Message::datagram(&failure).unwrap();
    assert_eq!(failure.body, &[4, 10, 1, 41]);
    assert_eq!(h.last_failure(), None);
}

#[path = "support/audio.rs"]
mod audio_fixture;
type RealAudio = gen_ims::host::audio::Adapter<Wire, audio_fixture::ScriptedFactory, Entropy>;
fn advance_audio(peer: &mut Peer, host: &mut Host<RealAudio>) -> Vec<Event> {
    audio_fixture::set_time((peer.now + 1) * 1000);
    peer.advance(host)
}
fn signal_with_media(peer: &mut Peer, rtp: &mut Vec<Vec<u8>>) -> Vec<u8> {
    while peer.wire.0.borrow().tx.front().is_some_and(|p| p[9] != 50) {
        rtp.push(next_packet(&peer.wire));
    }
    peer.request()
}
#[test]
fn registered_host_drives_real_audio_owner_codec_rtp_hold_and_priority_teardown() {
    audio_fixture::set_time(0);
    let factory = audio_fixture::ScriptedFactory::new();
    let observations = factory.0.clone();
    let adapter = gen_ims::host::audio::Adapter::new(factory, Entropy(80), audio_fixture::clock);
    let (mut h, mut p) = ready(adapter);
    let call = CallId::from_raw(50).unwrap();
    let mut rtp = Vec::new();
    audio_fixture::set_time(p.now * 1000);
    h.submit(Command {
        ticket: op(2),
        kind: CommandKind::Dial {
            call,
            number: DialNumber::new("12345").unwrap(),
            emergency: false,
        },
    })
    .unwrap();
    advance_audio(&mut p, &mut h);
    advance_audio(&mut p, &mut h);
    assert_eq!(
        observations.borrow().opens,
        0,
        "Prepare only reserves a UDP endpoint"
    );
    assert_eq!(observations.borrow().captures, 0);
    let invite = p.request();
    let invite = Message::datagram(&invite).unwrap();
    let offer = gen_ims::sdp::parse(core::str::from_utf8(invite.body).unwrap()).unwrap();
    let local_port = offer.port;
    p.response(&invite, "200 OK", AUDIO_SDP);
    let mut events = Vec::new();
    for _ in 0..5 {
        events.extend(advance_audio(&mut p, &mut h));
    }
    let ack = signal_with_media(&mut p, &mut rtp);
    assert_eq!(
        Message::datagram(&ack).unwrap().cseq().unwrap().1,
        gen_ims::sip::Method::Ack
    );
    assert!(events.iter().any(|e| matches!(
        e,
        Event::CallChanged {
            state: CallState::Active,
            ..
        }
    )));
    assert_eq!(observations.borrow().opens, 1);
    assert_eq!(observations.borrow().starts, 1);
    for _ in 0..25 {
        advance_audio(&mut p, &mut h);
    }
    while !p.wire.0.borrow().tx.is_empty() {
        rtp.push(next_packet(&p.wire));
    }
    assert!(!rtp.is_empty());
    for packet in &rtp {
        assert_eq!(packet[9], 17);
        assert_eq!(u16::from_be_bytes([packet[20], packet[21]]), local_port);
        assert_eq!(u16::from_be_bytes([packet[22], packet[23]]), 6000);
        assert_eq!(
            gen_media::rtp::Packet::parse(&packet[28..])
                .unwrap()
                .payload
                .len(),
            160
        );
    }
    let mut inbound = vec![0x80, 0, 0, 1, 0, 0, 0, 160, 0x22, 0x33, 0x44, 0x55];
    inbound.extend([7; 160]);
    p.wire
        .0
        .borrow_mut()
        .rx
        .push_back(frame(17, &udp(6000, local_port, &inbound, false), false));
    for _ in 0..100 {
        advance_audio(&mut p, &mut h);
    }
    assert!(observations.borrow().playbacks > 0);
    while !p.wire.0.borrow().tx.is_empty() {
        rtp.push(next_packet(&p.wire));
    }
    h.submit(Command {
        ticket: op(3),
        kind: CommandKind::Hold(call),
    })
    .unwrap();
    advance_audio(&mut p, &mut h);
    let held = signal_with_media(&mut p, &mut rtp);
    let held = Message::datagram(&held).unwrap();
    p.response(&held, "200 OK", &AUDIO_SDP.replace("sendrecv", "inactive"));
    let mut events = Vec::new();
    for _ in 0..5 {
        events.extend(advance_audio(&mut p, &mut h));
    }
    let ack = signal_with_media(&mut p, &mut rtp);
    assert_eq!(
        Message::datagram(&ack).unwrap().cseq().unwrap().1,
        gen_ims::sip::Method::Ack
    );
    assert!(events.iter().any(|e| matches!(
        e,
        Event::CallChanged {
            state: CallState::Held,
            ..
        }
    )));
    let captured = observations.borrow().captures;
    for _ in 0..25 {
        advance_audio(&mut p, &mut h);
    }
    assert_eq!(observations.borrow().captures, captured);
    h.revoke(5).unwrap();
    assert!(observations.borrow().stops > 0);
    let stops = observations.borrow().stops;
    // Hardware replacement during teardown must not repeatedly enqueue Stop
    // or prevent observation of its already queued completion.
    observations.borrow_mut().generation += 1;
    for _ in 0..3 {
        advance_audio(&mut p, &mut h);
    }
    assert_eq!(observations.borrow().stops, stops);
    assert!(observations.borrow().codec_revokes > 0);
    assert_eq!(observations.borrow().captures, captured);
    assert!(
        h.submit(Command {
            ticket: op(4),
            kind: CommandKind::Resume(call)
        })
        .is_err()
    );
}

#[test]
fn sms_stale_subscription_and_lost_transport_never_report_delivery() {
    let (mut h, mut p) = ready(UnavailableMedia);
    let tpdu = gen_telephony::sms::encode_submit(
        "+123",
        "Private",
        gen_telephony::sms::SubmitOptions {
            reference: 20,
            request_status: false,
            concatenation: None,
        },
    )
    .unwrap();
    let mut ticket = op(2);
    ticket.subscription = gen_telephony::SubscriptionId::from_raw(99).unwrap();
    assert_eq!(
        h.submit(Command {
            ticket,
            kind: CommandKind::SendSms {
                message: gen_telephony::MessageId::from_raw(2).unwrap(),
                tpdu: tpdu.clone()
            }
        }),
        Err(Error::Stale)
    );
    assert!(p.wire.0.borrow().tx.is_empty());
    h.submit(Command {
        ticket: op(2),
        kind: CommandKind::SendSms {
            message: gen_telephony::MessageId::from_raw(2).unwrap(),
            tpdu,
        },
    })
    .unwrap();
    p.advance(&mut h);
    let message = p.request();
    assert_eq!(
        Message::datagram(&message).unwrap().cseq().unwrap().1,
        gen_ims::sip::Method::Message
    );
    let events = progress(&mut h, 33000);
    assert!(events.contains(&Event::Completed {
        ticket: op(2),
        result: Err(Error::OutcomeUnknown)
    }));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::SmsAccepted { .. } | Event::Delivery { .. }))
    );
}

#[test]
fn malformed_mt_and_replayed_relay_ack_do_not_reset_registration_or_republish() {
    let (mut h, mut p) = ready(UnavailableMedia);
    let mut server = ServerPeer::new(p.offer);
    h.set_private_reception(true);
    // Valid RP envelope containing an invalid status-report TPDU.
    let invalid = sms_request(&p, 40, None, &[1, 5, 3, 0x91, 0x21, 0xf3, 0, 1, 2]);
    server.send(&mut p, &invalid);
    p.advance(&mut h);
    p.advance(&mut h);
    assert!(matches!(
        Message::datagram(&server.receive(&mut p)).unwrap().start,
        gen_ims::sip::StartLine::Response { status: 488, .. }
    ));
    assert_eq!(h.last_failure(), None);
    assert!(h.poll_delivery_report().is_none());
    let tpdu = gen_telephony::sms::encode_submit(
        "123",
        "A",
        gen_telephony::sms::SubmitOptions {
            reference: 21,
            request_status: false,
            concatenation: None,
        },
    )
    .unwrap();
    h.submit(Command {
        ticket: op(2),
        kind: CommandKind::SendSms {
            message: gen_telephony::MessageId::from_raw(2).unwrap(),
            tpdu,
        },
    })
    .unwrap();
    p.advance(&mut h);
    let bytes = p.request();
    let sent = Message::datagram(&bytes).unwrap();
    let ack = sms_request(&p, 41, sent.header("Call-ID").unwrap(), &[3, sent.body[1]]);
    server.send(&mut p, &ack);
    let e = p.advance(&mut h);
    assert!(e.contains(&Event::SmsAccepted {
        ticket: op(2),
        reference: 21
    }));
    p.advance(&mut h);
    let first = server.receive(&mut p);
    server.send(&mut p, &ack);
    let e = p.advance(&mut h);
    p.advance(&mut h);
    assert_eq!(server.receive(&mut p), first);
    assert!(!e.iter().any(|e| matches!(e, Event::SmsAccepted { .. })));
    assert_eq!(h.last_failure(), None);
}

#[test]
fn host_fixed_storage_size_is_accounted() {
    let host = core::mem::size_of::<Host<RealAudio>>();
    println!(
        "HostBackend with resident handle + two voice dialogs + SMS owners + AudioAdapter: {host} bytes"
    );
    assert!(
        host < 160 * 1024,
        "fixed supervisor owner budget, no full media PCM duplication"
    );
}

struct TcpPeer {
    port: u16,
    local: u16,
    sequence: u32,
    ack: u32,
    inbound: Option<gen_ipsec::Inbound>,
    outbound: Option<gen_ipsec::Outbound>,
}
impl TcpPeer {
    fn message(&mut self, wire: &Wire, host: &mut Host, now: &mut u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        for _ in 0..16 {
            bytes.extend(self.receive(wire, *now));
            if Message::datagram(&bytes).is_ok() {
                return bytes;
            }
            self.send(wire, *now, 0x10, b"");
            *now += 1;
            progress(host, *now);
            *now += 1;
            progress(host, *now);
        }
        panic!("peer SIP stream incomplete")
    }
    fn receive(&mut self, wire: &Wire, now: u64) -> Vec<u8> {
        loop {
            let packet = next_packet(wire);
            let mut clear = [0; 1500];
            let segment = if let Some(sa) = &mut self.inbound {
                if packet[9] == 6 {
                    assert!(
                        (packet[33] & 5) != 0,
                        "only old TCP teardown may remain plain"
                    );
                    assert_eq!(packet.len(), 20 + usize::from(packet[32] >> 4) * 4);
                    continue;
                }
                assert_eq!(packet[9], 50);
                let opened = sa.open(5, now, &packet[20..], &mut clear).unwrap();
                assert_eq!(opened.next_header, 6);
                opened.payload
            } else {
                assert_eq!(packet[9], 6);
                &packet[20..]
            };
            assert_eq!(u16::from_be_bytes([segment[2], segment[3]]), self.port);
            self.local = u16::from_be_bytes([segment[0], segment[1]]);
            let n = usize::from(segment[12] >> 4) * 4;
            let seq = u32::from_be_bytes(segment[4..8].try_into().unwrap());
            self.ack = seq
                .wrapping_add((segment.len() - n) as u32)
                .wrapping_add(u32::from(segment[13] & 2 != 0));
            if segment[13] & 2 != 0 {
                assert_eq!(segment.len(), n);
                return vec![];
            }
            if segment.len() > n {
                return segment[n..].to_vec();
            }
        }
    }
    fn send(&mut self, wire: &Wire, now: u64, flags: u8, body: &[u8]) {
        let mut segment = vec![0u8; 20];
        segment[..2].copy_from_slice(&self.port.to_be_bytes());
        segment[2..4].copy_from_slice(&self.local.to_be_bytes());
        segment[4..8].copy_from_slice(&self.sequence.to_be_bytes());
        segment[8..12].copy_from_slice(&self.ack.to_be_bytes());
        segment[12] = 0x50;
        segment[13] = flags;
        segment[14..16].copy_from_slice(&65535u16.to_be_bytes());
        segment.extend(body);
        let mut pseudo = vec![192, 0, 2, 2, 192, 0, 2, 1, 0, 6];
        pseudo.extend((segment.len() as u16).to_be_bytes());
        pseudo.extend(&segment);
        let sum = checksum(&pseudo);
        segment[16..18].copy_from_slice(&sum.to_be_bytes());
        self.sequence = self
            .sequence
            .wrapping_add(body.len() as u32)
            .wrapping_add(u32::from(flags & 2 != 0));
        let packet = if let Some(sa) = &mut self.outbound {
            let mut out = [0; 1500];
            let n = sa.seal(5, now, 6, &segment, &mut out).unwrap();
            frame(50, &out[..n], false)
        } else {
            frame(6, &segment, false)
        };
        wire.0.borrow_mut().rx.push_back(packet);
    }
}
#[test]
fn tcp_registration_frames_partial_challenge_then_switches_to_real_esp_stream() {
    let (mut host, wire, sim) = setup_transport(false, UnavailableMedia, Transport::Stream);
    host.submit(Command {
        ticket: ticket(),
        kind: CommandKind::Query,
    })
    .unwrap();
    progress(&mut host, 0);
    let mut peer = TcpPeer {
        port: 5060,
        local: 0,
        sequence: 10000,
        ack: 0,
        inbound: None,
        outbound: None,
    };
    assert!(peer.receive(&wire, 0).is_empty());
    peer.send(&wire, 0, 0x12, b"");
    progress(&mut host, 1);
    progress(&mut host, 2);
    let mut now = 2;
    let first = peer.message(&wire, &mut host, &mut now);
    let first = Message::datagram(&first).unwrap();
    assert!(first.header("Via").unwrap().unwrap().contains("TCP"));
    let offer = ServerList::parse(first.header("Security-Client").unwrap().unwrap())
        .unwrap()
        .select()
        .unwrap()
        .parameters
        .unwrap();
    let challenge = response(
        &first,
        "401 Unauthorized",
        "WWW-Authenticate: Digest realm=\"ims.example\",nonce=\"AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=\",algorithm=AKAv1-MD5,qop=\"auth\"\r\nSecurity-Server: ipsec-3gpp;alg=null;ealg=aes-gcm-us;spi-c=2049;spi-s=2050;port-c=50000;port-s=50001\r\n",
    );
    for chunk in challenge.as_bytes().chunks(111) {
        now += 1;
        peer.send(&wire, now, 0x18, chunk);
        progress(&mut host, now);
    }
    assert_eq!(sim.borrow().0, 1);
    now += 1;
    progress(&mut host, now);
    peer.port = 50001;
    peer.sequence = 20000;
    peer.inbound = Some(
        gen_ipsec::Inbound::new(
            association(2050),
            Zeroizing::new(core::array::from_fn(|i| i as u8)),
            [0x99, 0xca, 0x23, 0x18],
            now,
        )
        .unwrap(),
    );
    peer.outbound = Some(
        gen_ipsec::Outbound::new(
            association(offer.spi_client),
            Zeroizing::new(core::array::from_fn(|i| i as u8)),
            [0x99, 0xca, 0x23, 0x1b],
            now,
        )
        .unwrap(),
    );
    assert!(peer.receive(&wire, now).is_empty());
    peer.send(&wire, now, 0x12, b"");
    now += 1;
    progress(&mut host, now);
    now += 1;
    progress(&mut host, now);
    let protected = peer.message(&wire, &mut host, &mut now);
    let protected = Message::datagram(&protected).unwrap();
    assert!(protected.header("Security-Verify").unwrap().is_some());
    let success = response(
        &protected,
        "200 OK",
        &format!(
            "Authentication-Info: rspauth=\"b6ae9a9975605d70710431391b72f9ba\",qop=auth,cnonce=\"505152535455565758595a5b5c5d5e5f\",nc=00000001\r\nContact: {};expires=60\r\n",
            protected.header("Contact").unwrap().unwrap()
        ),
    );
    peer.send(&wire, now, 0x18, success.as_bytes());
    now += 1;
    let events = progress(&mut host, now);
    assert!(events.iter().any(|e| matches!(
        e,
        Event::Registration {
            state: Registration::Home,
            ..
        }
    )));
    assert_eq!(host.last_failure(), None);
    assert!(
        !host.discover_subscriptions().unwrap()[0]
            .unwrap()
            .capabilities
            .voice
    );
}

#[test]
fn status_reports_and_wap_have_distinct_receipts_and_wap_revocation_cannot_ack() {
    let (mut h, mut p) = ready(UnavailableMedia);
    let mut server = ServerPeer::new(p.offer);
    h.set_private_reception(true);
    let mut raw = [0; 240];
    let n = gen_telephony::sms::decode_hex(
        b"02040A912143658709621151214365006211512153650000",
        &mut raw,
    )
    .unwrap();
    let mut rp = vec![1, 11, 3, 0x91, 0x21, 0xf3, 0, n as u8];
    rp.extend(&raw[..n]);
    let request = sms_request(&p, 50, None, &rp);
    server.send(&mut p, &request);
    p.advance(&mut h);
    p.advance(&mut h);
    server.receive(&mut p);
    let report = h.poll_delivery_report().unwrap();
    assert_eq!(report.raw_tpdu.as_bytes(), &raw[..n]);
    assert!(h.poll_received().is_none());
    h.acknowledge_received(report.token).unwrap();
    p.advance(&mut h);
    p.advance(&mut h);
    let ack = p.request();
    let ack = Message::datagram(&ack).unwrap();
    assert_eq!(ack.body, &[2, 11]);
    p.response(&ack, "202 Accepted", "");
    p.advance(&mut h);
    let n = gen_telephony::sms::decode_hex(
        b"400A9121436587090004621151214365000B0605040B8423F070757368",
        &mut raw,
    )
    .unwrap();
    let mut rp = vec![1, 12, 3, 0x91, 0x21, 0xf3, 0, n as u8];
    rp.extend(&raw[..n]);
    let request = sms_request(&p, 51, None, &rp);
    server.send(&mut p, &request);
    p.advance(&mut h);
    p.advance(&mut h);
    assert!(matches!(
        Message::datagram(&server.receive(&mut p)).unwrap().start,
        gen_ims::sip::StartLine::Response { status: 488, .. }
    ));
    assert!(h.poll_wap_push().is_none());
    h.set_wap_reception(true);
    let request = sms_request(&p, 52, None, &rp);
    server.send(&mut p, &request);
    p.advance(&mut h);
    p.advance(&mut h);
    server.receive(&mut p);
    let wap = h.poll_wap_push().unwrap();
    assert_eq!(wap.message.data(), b"push");
    assert!(h.poll_received().is_none());
    h.set_wap_reception(false);
    assert_eq!(h.acknowledge_received(wap.token), Err(Error::Forbidden));
    p.advance(&mut h);
    p.advance(&mut h);
    let error = p.request();
    assert_eq!(Message::datagram(&error).unwrap().body, &[4, 12, 1, 41]);
    assert_eq!(h.last_failure(), None);
}
