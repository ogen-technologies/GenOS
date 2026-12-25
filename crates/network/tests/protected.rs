use gen_hal::services::{DeviceError, NetworkDevice};
use gen_network::{
    protected::{Action, Device, Error, Packet, Protection},
    resident::LinkMedium,
};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};
#[derive(Default)]
struct Queue {
    rx: VecDeque<Vec<u8>>,
    tx: Vec<Vec<u8>>,
}
struct Wire(Rc<RefCell<Queue>>);
impl NetworkDevice for Wire {
    fn address(&self) -> [u8; 6] {
        [2, 0, 0, 0, 0, 1]
    }
    fn transmit(&mut self, p: &[u8]) -> Result<(), DeviceError> {
        self.0.borrow_mut().tx.push(p.to_vec());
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
struct Policy;
impl Protection for Policy {
    fn outbound(&mut self, p: Packet<'_>, o: &mut [u8]) -> Result<Action, Error> {
        if p.protocol != 17 {
            return Err(Error::Denied);
        }
        o[..p.payload.len()].copy_from_slice(p.payload);
        o[p.payload.len()..p.payload.len() + 40].fill(0xa5);
        Ok(Action::Replace {
            protocol: 50,
            length: p.payload.len() + 40,
        })
    }
    fn inbound(&mut self, p: Packet<'_>, o: &mut [u8]) -> Result<Action, Error> {
        if p.protocol != 50 || p.payload.len() < 40 {
            return Err(Error::Denied);
        }
        let n = p.payload.len() - 40;
        o[..n].copy_from_slice(&p.payload[..n]);
        Ok(Action::Replace {
            protocol: 17,
            length: n,
        })
    }
}
fn sum(b: &[u8]) -> u16 {
    let mut s = 0u32;
    for p in b.chunks(2) {
        s += (u32::from(p[0]) << 8) | u32::from(*p.get(1).unwrap_or(&0));
    }
    while s > 65535 {
        s = (s & 65535) + (s >> 16)
    }
    !(s as u16)
}
fn frame(protocol: u8, len: usize, v6: bool) -> Vec<u8> {
    let mut b = vec![0; if v6 { 40 } else { 20 }];
    if v6 {
        b[0] = 0x60;
        b[4..6].copy_from_slice(&(len as u16).to_be_bytes());
        b[6] = protocol;
        b[7] = 64;
        b[8..10].copy_from_slice(&[0xfd, 0]);
        b[23] = 1;
        b[24..26].copy_from_slice(&[0xfd, 0]);
        b[39] = 2;
    } else {
        b[0] = 0x45;
        b[2..4].copy_from_slice(&((len + 20) as u16).to_be_bytes());
        b[8] = 64;
        b[9] = protocol;
        b[12..16].copy_from_slice(&[192, 0, 2, 1]);
        b[16..20].copy_from_slice(&[192, 0, 2, 2]);
        let c = sum(&b);
        b[10..12].copy_from_slice(&c.to_be_bytes());
    }
    b.resize(b.len() + len, 0x55);
    b
}
#[test]
fn packet_transform_preserves_headers_lengths_checksums_and_explicit_mtu() {
    for v6 in [false, true] {
        let q = Rc::new(RefCell::new(Queue::default()));
        let mut d = Device::new(Wire(q.clone()), LinkMedium::Ip, Policy);
        let input = frame(17, 100, v6);
        d.transmit(&input).unwrap();
        let out = q.borrow_mut().tx.pop().unwrap();
        assert_eq!(out.len(), input.len() + 40);
        assert_eq!(out[if v6 { 6 } else { 9 }], 50);
        if !v6 {
            assert_eq!(sum(&out[..20]), 0);
        }
        q.borrow_mut().rx.push_back(out);
        let mut b = [0xcc; 1514];
        let n = d.receive(&mut b).unwrap().unwrap();
        assert_eq!(&b[..n], &input);
        assert!(b[n..].iter().all(|b| *b == 0));
        let big = frame(17, if v6 { 1421 } else { 1441 }, v6);
        assert_eq!(d.transmit(&big), Err(DeviceError::Failed));
        assert!(q.borrow().tx.is_empty());
    }
}
#[test]
fn fragments_invalid_checksum_and_extension_chains_never_bypass_policy() {
    let q = Rc::new(RefCell::new(Queue::default()));
    let mut d = Device::new(Wire(q.clone()), LinkMedium::Ip, Policy);
    let mut fragment = frame(17, 32, false);
    fragment[6] = 0x20;
    fragment[10..12].fill(0);
    let c = sum(&fragment[..20]);
    fragment[10..12].copy_from_slice(&c.to_be_bytes());
    let mut bad = frame(17, 32, false);
    bad[12] ^= 1;
    for p in [
        fragment,
        bad,
        frame(44, 32, true),
        frame(43, 32, true),
        frame(6, 32, false),
    ] {
        q.borrow_mut().rx.push_back(p.clone());
        let mut out = [0xa5; 1514];
        assert_eq!(d.receive(&mut out), Ok(Some(0)));
        assert!(out.iter().all(|v| *v == 0));
        assert_eq!(d.transmit(&p), Err(DeviceError::Failed));
    }
    assert!(q.borrow().tx.is_empty());
    assert_eq!(d.counters().rejected, 10);
}
