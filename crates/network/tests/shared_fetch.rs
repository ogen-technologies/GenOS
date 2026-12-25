use gen_hal::services::{DeviceError, NetworkDevice};
use gen_network::{
    Connection, Error, Request, fetch_on,
    resident::{
        Address, Authority, Configuration, Endpoint, Epochs, LinkMedium, NetworkOwner,
        SharedNetwork,
    },
};
use std::{
    cell::{Cell, RefCell},
    future::Future,
    rc::Rc,
    task::{Context, Poll, Waker},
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
    fn transmit(&mut self, packet: &[u8]) -> Result<(), DeviceError> {
        self.sent.borrow_mut().push(packet.to_vec());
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

#[test]
fn revocation_before_first_future_poll_never_reopens_a_stream_or_resets_shared_link() {
    revocation_before_first_poll(false);
}
#[test]
fn native_application_context_preserves_the_shared_revocation_boundary() {
    revocation_before_first_poll(true);
}
fn revocation_before_first_poll(application_context: bool) {
    let sent = Rc::new(RefCell::new(Vec::new()));
    let dropped = Rc::new(Cell::new(0));
    let network = SharedNetwork::new(
        NetworkOwner::new(
            Device {
                sent: sent.clone(),
                dropped: dropped.clone(),
            },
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
    );
    let peer = Endpoint {
        address: Address::V4([10, 0, 0, 2]),
        port: 443,
    };
    let connection = Connection::on(
        network.clone(),
        Authority::Application,
        50_000,
        peer,
        60_000,
        || 1,
    )
    .unwrap();
    let mut seed = [0x51; 32];
    let request = Request {
        epoch: 1_800_000_000,
        root: include_bytes!("fixtures/ca.der"),
        host: "store.ogen.test",
        path: "/catalog/v1",
    };
    let mut future: core::pin::Pin<
        Box<dyn Future<Output = Result<gen_network::http::Response, Error>> + '_>,
    > = if application_context {
        Box::pin(gen_network::fetch_application_on(
            connection,
            request,
            gen_network::http::BrowserContext {
                origin: "https://store.ogen.test",
                application: "ogen-os-store-v1",
            },
            &mut seed,
        ))
    } else {
        Box::pin(fetch_on(connection, request, &mut seed))
    };
    network.revoke(Authority::Application, 2).unwrap();
    assert!(matches!(
        future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Err(Error::Closed))
    ));
    drop(future);
    // The retained interface can announce its public address through ARP.
    // It must not send the cancelled SYN or any private IP/TLS payload.
    assert!(
        sent.borrow()
            .iter()
            .all(|p| p.get(12..14) == Some(&[0x08, 0x06]))
    );
    assert_eq!(
        dropped.get(),
        0,
        "cancelling a fetch reset the shared device"
    );
    let before = sent.borrow().len();
    let current = Connection::on(
        network.clone(),
        Authority::Application,
        50_001,
        peer,
        60_000,
        || 1_001,
    )
    .unwrap();
    // smoltcp preserves the link's one-second neighbour-discovery backoff.
    network.poll(1_001).unwrap();
    assert!(
        sent.borrow().len() > before,
        "the shared link did not remain usable"
    );
    drop(current);
    drop(network);
    assert_eq!(dropped.get(), 1);
    assert!(seed.iter().all(|&b| b == 0));
}
