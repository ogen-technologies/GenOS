//! Host-only WSS proof against a disposable local TLS/gen-node fixture. The
//! production Task, certificate verifier, shared TCP owner and codec are used
//! unchanged. A second smoltcp stack bridges only ciphertext to localhost.
use gen_hal::services::{DeviceError, NetworkDevice};
use gen_network::{
    Connection,
    resident::{
        Address, Authority, Configuration, Endpoint, Epochs, LinkMedium, NetworkOwner,
        SharedNetwork,
    },
    websocket,
};
use smoltcp::{
    iface::{Config, Interface, SocketHandle, SocketSet},
    phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken},
    socket::tcp,
    time::Instant,
    wire::{EthernetAddress, HardwareAddress, IpAddress, IpCidr, IpEndpoint},
};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    net::TcpStream,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    sync::OnceLock,
    time::{Duration, Instant as Wall},
};
use zeroize::Zeroizing;
static START: OnceLock<Wall> = OnceLock::new();
fn now() -> u64 {
    u64::try_from(START.get_or_init(Wall::now).elapsed().as_millis())
        .expect("fixture monotonic time")
}
#[derive(Default)]
struct Wire {
    rx: VecDeque<Vec<u8>>,
    tx: VecDeque<Vec<u8>>,
}
struct Rx(Vec<u8>);
struct Tx<'a>(&'a mut VecDeque<Vec<u8>>);
impl RxToken for Rx {
    fn consume<R, F>(self, f: F) -> R
    where
        F: FnOnce(&[u8]) -> R,
    {
        f(&self.0)
    }
}
impl TxToken for Tx<'_> {
    fn consume<R, F>(self, len: usize, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        let mut bytes = vec![0; len];
        let result = f(&mut bytes);
        self.0.push_back(bytes);
        result
    }
}
impl Device for Wire {
    type RxToken<'a> = Rx;
    type TxToken<'a> = Tx<'a>;
    fn receive(&mut self, _: Instant) -> Option<(Rx, Tx<'_>)> {
        let bytes = self.rx.pop_front()?;
        Some((Rx(bytes), Tx(&mut self.tx)))
    }
    fn transmit(&mut self, _: Instant) -> Option<Tx<'_>> {
        (self.tx.len() < 64).then_some(Tx(&mut self.tx))
    }
    fn capabilities(&self) -> DeviceCapabilities {
        let mut c = DeviceCapabilities::default();
        c.medium = Medium::Ethernet;
        c.max_transmission_unit = 1514;
        c
    }
}
struct Bridge {
    wire: Wire,
    interface: Interface,
    sockets: SocketSet<'static>,
    handle: SocketHandle,
    host: TcpStream,
    host_closed: bool,
}
impl Bridge {
    fn new(port: u16) -> Self {
        let host = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
            .expect("local fixture connection");
        host.set_nonblocking(true).unwrap();
        let mut wire = Wire::default();
        let config = Config::new(HardwareAddress::Ethernet(EthernetAddress([
            2, 0, 0, 0, 0, 2,
        ])));
        let mut interface = Interface::new(config, &mut wire, Instant::from_millis(now() as i64));
        interface.update_ip_addrs(|list| {
            list.push(IpCidr::new(IpAddress::v4(10, 0, 2, 2), 24))
                .unwrap();
        });
        let mut socket = tcp::Socket::new(
            tcp::SocketBuffer::new(vec![0; 32768]),
            tcp::SocketBuffer::new(vec![0; 32768]),
        );
        socket
            .listen(IpEndpoint::new(IpAddress::v4(10, 0, 2, 2), port))
            .unwrap();
        let mut sockets = SocketSet::new(Vec::new());
        let handle = sockets.add(socket);
        Self {
            wire,
            interface,
            sockets,
            handle,
            host,
            host_closed: false,
        }
    }
    fn progress(&mut self) -> Result<(), DeviceError> {
        self.interface.poll(
            Instant::from_millis(now() as i64),
            &mut self.wire,
            &mut self.sockets,
        );
        let socket = self.sockets.get_mut::<tcp::Socket>(self.handle);
        if socket.can_recv() {
            socket
                .recv(|bytes| match self.host.write(bytes) {
                    Ok(n) => (n, Ok(())),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => (0, Ok(())),
                    Err(_) => (0, Err(DeviceError::Failed)),
                })
                .map_err(|_| DeviceError::Failed)??;
        }
        if socket.can_send() && !self.host_closed {
            let mut bytes = [0; 8192];
            let room = bytes
                .len()
                .min(socket.send_capacity().saturating_sub(socket.send_queue()));
            match self.host.read(&mut bytes[..room]) {
                Ok(0) => {
                    self.host_closed = true;
                    socket.close();
                }
                Ok(n) => {
                    let sent = socket
                        .send_slice(&bytes[..n])
                        .map_err(|_| DeviceError::Failed)?;
                    if sent != n {
                        return Err(DeviceError::Failed);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => return Err(DeviceError::Failed),
            }
        }
        self.interface.poll(
            Instant::from_millis(now() as i64),
            &mut self.wire,
            &mut self.sockets,
        );
        Ok(())
    }
}
impl NetworkDevice for Bridge {
    fn address(&self) -> [u8; 6] {
        [2, 0, 0, 0, 0, 1]
    }
    fn receive(&mut self, out: &mut [u8]) -> Result<Option<usize>, DeviceError> {
        self.progress()?;
        let Some(bytes) = self.wire.tx.pop_front() else {
            return Ok(None);
        };
        if out.len() < bytes.len() {
            return Err(DeviceError::Bounds);
        }
        out[..bytes.len()].copy_from_slice(&bytes);
        Ok(Some(bytes.len()))
    }
    fn transmit(&mut self, bytes: &[u8]) -> Result<(), DeviceError> {
        if self.wire.rx.len() == 64 {
            return Err(DeviceError::Failed);
        }
        self.wire.rx.push_back(bytes.into());
        Ok(())
    }
}
fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    assert!(args.len() == 2, "usage: websocket_probe PRIVATE_CONFIG");
    let meta = std::fs::metadata(&args[1]).expect("private fixture config");
    assert_eq!(
        meta.permissions().mode() & 0o077,
        0,
        "fixture config must be private"
    );
    let config = Zeroizing::new(std::fs::read_to_string(&args[1]).expect("fixture configuration"));
    // Lines: port, CA DER path, UTC seconds, Receive bearer, hello JSON (may be
    // empty), DNS name, expected close code, minimum messages, optional ACK JSON.
    // Native push.event also exercises a private synchronised fixture receipt
    // before ACK; this harness never opens a personal vault or decrypts content.
    let fields: Vec<_> = config.lines().collect();
    assert!(fields.len() >= 8, "fixture config fields");
    let port = fields[0].parse().expect("fixture port");
    let ca = std::fs::read(fields[1]).expect("fixture CA");
    let utc = fields[2].parse().expect("fixture UTC");
    let expected: u16 = fields[6].parse().expect("expected close");
    let minimum: usize = fields[7].parse().expect("minimum messages");
    let required_publisher: u64 = fields.get(9).and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut publisher_sequence = 0;
    let network = SharedNetwork::new(
        NetworkOwner::new(
            Bridge::new(port),
            Configuration {
                medium: LinkMedium::Ethernet,
                ipv4: Some(([10, 0, 2, 15], 24)),
                ipv6: None,
                gateway4: Some([10, 0, 2, 2]),
                gateway6: None,
            },
            Epochs {
                application: 1,
                system: 1,
            },
            now(),
            0x74657374,
        )
        .unwrap(),
    );
    let connection = Connection::on(
        network.clone(),
        Authority::System,
        50_000,
        Endpoint {
            address: Address::V4([10, 0, 2, 2]),
            port,
        },
        120_000,
        now,
    )
    .unwrap();
    let mut seed = [0; 32];
    std::fs::File::open("/dev/urandom")
        .unwrap()
        .read_exact(&mut seed)
        .unwrap();
    let mut task = websocket::Task::tls(
        connection,
        websocket::Endpoint {
            host: fields[5],
            port,
            origin: websocket::ORIGIN,
            root: &ca,
            utc,
            bearer: fields[3],
        },
        &mut seed,
    )
    .unwrap();
    assert_eq!(seed, [0; 32]);
    if !fields[4].is_empty() {
        task.send(fields[4]).unwrap();
    }
    let mut messages = 0;
    let mut ping = false;
    let mut pong = false;
    let mut ack = false;
    let mut ack_at = None;
    let mut requested_close = false;
    let mut ready = false;
    let prefix = std::path::PathBuf::from(&args[1]);
    let deadline = Wall::now() + Duration::from_secs(30);
    let mut output = Zeroizing::new(vec![0; websocket::MESSAGE_BYTES]);
    loop {
        assert!(Wall::now() < deadline, "local WSS fixture deadline");
        if let Some(result) = task.poll() {
            let close = result.expect("WSS transport result");
            assert_eq!(close.code, Some(expected));
            assert!(messages >= minimum);
            if expected == 1000 {
                assert!(pong, "matching native Pong");
            }
            println!(
                "WSS_PROBE_OK messages={messages} close={expected} pong={pong} application_epoch_retired={ping} fixture_receipt_ack={ack} publisher_sequence={publisher_sequence}"
            );
            break;
        }
        if task.connected() && !ping {
            network.revoke(Authority::Application, 2).unwrap();
            task.ping(b"ogen-wss-probe").unwrap();
            ping = true;
        }
        if let Some(n) = task.pong(&mut output).unwrap() {
            pong |= &output[..n] == b"ogen-wss-probe";
        }
        if let Some(n) = task.receive(&mut output).unwrap() {
            let frame: serde_json::Value =
                serde_json::from_slice(&output[..n]).expect("fixture canonical frame");
            messages += 1;
            if frame["type"] == "push.ready" && !ready {
                let mut marker = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(prefix.with_extension("ready"))
                    .expect("private ready receipt");
                marker.write_all(b"ready\n").unwrap();
                marker.sync_all().unwrap();
                ready = true;
            }
            if frame["type"] == "push.event" {
                let data = &frame["data"];
                for key in ["deliveryId", "digest"] {
                    let s = data[key].as_str().expect("fixture metadata field");
                    assert!(
                        s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()),
                        "fixture identity bound"
                    );
                }
                let sequence = data["sequence"].as_str().expect("fixture sequence");
                assert!(sequence.parse::<u64>().is_ok_and(|n| n > 0));
                publisher_sequence = publisher_sequence.max(
                    data["publisherSequence"]
                        .as_str()
                        .expect("publisher sequence")
                        .parse::<u64>()
                        .expect("publisher number"),
                );
                let mut receipt = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(prefix.with_extension(format!("sealed.{sequence}")))
                    .expect("private fixture receipt");
                receipt.write_all(&output[..n]).unwrap();
                receipt.sync_all().unwrap();
                std::fs::File::open(prefix.parent().unwrap())
                    .unwrap()
                    .sync_all()
                    .unwrap();
                let response=Zeroizing::new(serde_json::to_string(&serde_json::json!({"type":"push.ack","data":{"v":1,"deliveryId":data["deliveryId"],"sequence":sequence,"digest":data["digest"]}})).unwrap());
                task.send(&response).unwrap();
                ack = true;
                ack_at = Some(Wall::now());
            }
            if !ack && fields.get(8).is_some_and(|v| !v.is_empty()) {
                task.send(fields[8]).unwrap();
                ack = true;
                ack_at = Some(Wall::now());
            }
        }
        if !requested_close
            && expected == 1000
            && messages >= minimum
            && publisher_sequence >= required_publisher
            && pong
            && task.outbound_idle()
            && ack_at.is_none_or(|at| at.elapsed() >= Duration::from_millis(250))
        {
            task.close(1000).unwrap();
            requested_close = true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}
