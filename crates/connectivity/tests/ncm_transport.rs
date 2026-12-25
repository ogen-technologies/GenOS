use gen_connectivity::{Failure, ncm::Network, wire::ncm};
use gen_hal::{
    connectivity::UsbBulkTransport,
    services::{DeviceError, NetworkDevice},
};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

#[derive(Default)]
struct Endpoint {
    receive: VecDeque<Vec<u8>>,
    sent: Vec<Vec<u8>>,
    writable: bool,
    stops: usize,
    reads: usize,
}
struct Bulk(Rc<RefCell<Endpoint>>);
impl UsbBulkTransport for Bulk {
    fn receive(&mut self, output: &mut [u8]) -> Result<Option<usize>, Failure> {
        let mut io = self.0.borrow_mut();
        io.reads += 1;
        let Some(bytes) = io.receive.pop_front() else {
            return Ok(None);
        };
        if bytes.len() > output.len() {
            return Err(Failure::Capacity);
        }
        output[..bytes.len()].copy_from_slice(&bytes);
        Ok(Some(bytes.len()))
    }
    fn can_transmit(&mut self) -> Result<bool, Failure> {
        Ok(self.0.borrow().writable)
    }
    fn transmit(&mut self, input: &[u8]) -> Result<bool, Failure> {
        let mut io = self.0.borrow_mut();
        if !io.writable {
            return Ok(false);
        }
        io.sent.push(input.to_vec());
        Ok(true)
    }
    fn stop(&mut self) {
        self.0.borrow_mut().stops += 1;
    }
}

#[test]
fn aggregates_receive_once_then_delivers_only_validated_ethernet_frames() {
    let io = Rc::new(RefCell::new(Endpoint::default()));
    let first = [3; 64];
    let second = [5; 70];
    let mut ntb = [0; 256];
    let length = ncm::encode(0, &[&first, &second], &mut ntb, 1514).unwrap();
    io.borrow_mut().receive.push_back(ntb[..length].to_vec());
    let mut network = Network::new(Bulk(io.clone()), [2, 0, 0, 0, 0, 1]).unwrap();
    assert_eq!(network.receive(&mut [0; 10]), Err(DeviceError::Bounds));
    let mut frame = [0; 1514];
    assert_eq!(network.receive(&mut frame), Ok(Some(first.len())));
    assert_eq!(&frame[..first.len()], &first);
    assert_eq!(network.receive(&mut frame), Ok(Some(second.len())));
    assert_eq!(&frame[..second.len()], &second);
    assert_eq!(io.borrow().reads, 1);
    assert_eq!(network.receive(&mut frame), Ok(None));
}

#[test]
fn transmit_backpressure_does_not_advance_sequence_or_send_a_partial_block() {
    let io = Rc::new(RefCell::new(Endpoint::default()));
    let mut network = Network::new(Bulk(io.clone()), [2, 0, 0, 0, 0, 1]).unwrap();
    assert_eq!(network.can_transmit(), Ok(false));
    assert_eq!(network.transmit(&[1; 64]), Err(DeviceError::Timeout));
    assert!(io.borrow().sent.is_empty());
    io.borrow_mut().writable = true;
    network.transmit(&[1; 64]).unwrap();
    network.transmit(&[2; 64]).unwrap();
    let io = io.borrow();
    for (index, bytes) in io.sent.iter().enumerate() {
        let ntb = ncm::Ntb::decode(bytes, 1514).unwrap();
        assert_eq!(ntb.sequence, index as u16);
        assert_eq!(ntb.datagrams().next().unwrap(), &[index as u8 + 1; 64]);
    }
}

#[test]
fn endpoint_revocation_is_immediate_and_drop_does_not_double_teardown() {
    let io = Rc::new(RefCell::new(Endpoint::default()));
    let mut network = Network::new(Bulk(io.clone()), [2, 0, 0, 0, 0, 1]).unwrap();
    network.stop();
    assert_eq!(io.borrow().stops, 1);
    assert_eq!(network.can_transmit(), Err(DeviceError::Unavailable));
    assert_eq!(
        network.receive(&mut [0; 1514]),
        Err(DeviceError::Unavailable)
    );
    assert_eq!(network.transmit(&[0; 64]), Err(DeviceError::Unavailable));
    drop(network);
    assert_eq!(io.borrow().stops, 1);
}
