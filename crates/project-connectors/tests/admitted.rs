use core::task::Poll;
use gen_hal::services::{DeviceError, NetworkDevice};
use gen_network::{
    Connection,
    resident::{
        Address, Authority, Configuration, Endpoint, Epochs, LinkMedium, NetworkOwner,
        SharedNetwork,
    },
};
use gen_project_connectors::transport::{
    Error, Port,
    network::{NetworkPort, PlainEndpoint, TlsEndpoint},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
struct Device {
    sent: Rc<RefCell<Vec<Vec<u8>>>>,
    dropped: Rc<Cell<usize>>,
}
impl NetworkDevice for Device {
    fn address(&self) -> [u8; 6] {
        [2, 0, 0, 0, 0, 1]
    }
    fn can_transmit(&mut self) -> Result<bool, DeviceError> {
        Ok(true)
    }
    fn transmit(&mut self, bytes: &[u8]) -> Result<(), DeviceError> {
        self.sent.borrow_mut().push(bytes.to_vec());
        Ok(())
    }
    fn receive(&mut self, _: &mut [u8]) -> Result<Option<usize>, DeviceError> {
        Ok(None)
    }
}
impl Drop for Device {
    fn drop(&mut self) {
        self.dropped.set(self.dropped.get() + 1);
    }
}
fn network(sent: Rc<RefCell<Vec<Vec<u8>>>>, dropped: Rc<Cell<usize>>) -> SharedNetwork<Device> {
    SharedNetwork::new(
        NetworkOwner::new(
            Device { sent, dropped },
            Configuration {
                medium: LinkMedium::Ethernet,
                ipv4: Some(([10, 0, 0, 1], 24)),
                ipv6: None,
                gateway4: None,
                gateway6: None,
            },
            Epochs {
                application: 1,
                system: 1,
            },
            0,
            31,
        )
        .unwrap(),
    )
}
fn stream(network: &SharedNetwork<Device>, local: u16) -> Connection<Device> {
    Connection::on(
        network.clone(),
        Authority::Application,
        local,
        Endpoint {
            address: Address::V4([10, 0, 0, 2]),
            port: 443,
        },
        60000,
        || 1,
    )
    .unwrap()
}
#[test]
fn admitted_tls_revocation_before_first_poll_never_sends_private_bytes_or_resets_link() {
    let sent = Rc::new(RefCell::new(Vec::new()));
    let dropped = Rc::new(Cell::new(0));
    let network = network(sent.clone(), dropped.clone());
    let mut seed = [0x51; 32];
    let mut port = NetworkPort::tls(
        stream(&network, 50000),
        TlsEndpoint {
            host: "store.ogen.test",
            port: 443,
            root: include_bytes!("../../network/tests/fixtures/ca.der"),
            utc: 1_800_000_000,
        },
        &mut seed,
    )
    .unwrap();
    assert_eq!(seed, [0; 32]);
    assert_eq!(port.binding(), ("store.ogen.test", 443));
    network.revoke(Authority::Application, 2).unwrap();
    assert_eq!(port.poll_open(), Poll::Ready(Err(Error::Closed)));
    drop(port);
    assert_eq!(dropped.get(), 0);
    assert!(sent.borrow().iter().all(|p| p.get(12..14) == Some(&[8, 6])));
    drop(stream(&network, 50001));
    drop(network);
    assert_eq!(dropped.get(), 1);
}
#[test]
fn cleartext_is_opt_in_and_pending_tls_is_never_reported_ready() {
    let sent = Rc::new(RefCell::new(Vec::new()));
    let dropped = Rc::new(Cell::new(0));
    let network = network(sent, dropped.clone());
    assert!(matches!(
        NetworkPort::plain(
            stream(&network, 50000),
            PlainEndpoint {
                host: "industrial.example",
                port: 443,
                allow_cleartext: false
            }
        ),
        Err(Error::Denied)
    ));
    let mut seed = [3; 32];
    let mut port = NetworkPort::tls(
        stream(&network, 50001),
        TlsEndpoint {
            host: "industrial.example",
            port: 443,
            root: include_bytes!("../../network/tests/fixtures/ca.der"),
            utc: 1_800_000_000,
        },
        &mut seed,
    )
    .unwrap();
    for _ in 0..5 {
        assert!(port.poll_open().is_pending());
    }
    port.close();
    assert_eq!(port.poll_open(), Poll::Ready(Err(Error::Closed)));
    drop(port);
    assert_eq!(dropped.get(), 0);
    drop(network);
    assert_eq!(dropped.get(), 1);
}
