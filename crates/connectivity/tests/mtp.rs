use gen_connectivity::{
    Failure,
    mtp::{self, Capability, Metadata, SelectedFiles, Selection, Server, Transport},
    wire::mtp::{Header, Kind},
};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

const SCOPE: Selection = Selection {
    unlock_epoch: 7,
    grant: 20,
};
const FILE: Capability = Capability {
    object: 100,
    revision: 3,
};
#[derive(Default)]
struct Bus {
    input: VecDeque<Vec<u8>>,
    output: Vec<(Vec<u8>, bool)>,
    stopped: usize,
    cancelled: Vec<u32>,
    resets: usize,
    blocked: bool,
}
struct Usb(Rc<RefCell<Bus>>);
impl Transport for Usb {
    fn receive(&mut self, out: &mut [u8]) -> Result<Option<usize>, Failure> {
        let mut bus = self.0.borrow_mut();
        let Some(mut bytes) = bus.input.pop_front() else {
            return Ok(None);
        };
        let n = bytes.len().min(out.len());
        out[..n].copy_from_slice(&bytes[..n]);
        if n < bytes.len() {
            bytes.drain(..n);
            bus.input.push_front(bytes);
        }
        Ok(Some(n))
    }
    fn transmit(&mut self, bytes: &[u8], end: bool) -> Result<bool, Failure> {
        let mut bus = self.0.borrow_mut();
        if bus.blocked {
            return Ok(false);
        }
        bus.output.push((bytes.to_vec(), end));
        Ok(true)
    }
    fn cancel(&mut self, transaction: u32) -> Result<(), Failure> {
        let mut bus = self.0.borrow_mut();
        bus.cancelled.push(transaction);
        bus.input.clear();
        Ok(())
    }
    fn stop(&mut self) {
        self.0.borrow_mut().stopped += 1;
    }
    fn reset(&mut self) -> Result<(), Failure> {
        let mut bus = self.0.borrow_mut();
        bus.input.clear();
        bus.resets += 1;
        Ok(())
    }
}
struct Store {
    valid: bool,
    allowed: bool,
    blocked: bool,
    revoke_during_read: bool,
    bytes: Vec<u8>,
    lookups: Vec<u64>,
    reads: Vec<(u32, usize)>,
    revoked: usize,
}
struct Files(Rc<RefCell<Store>>);
impl SelectedFiles for Files {
    fn valid(&self, selection: Selection) -> bool {
        selection == SCOPE && self.0.borrow().valid
    }
    fn permits(&self, selection: Selection, object: Capability) -> bool {
        self.valid(selection) && self.0.borrow().allowed && object == FILE
    }
    fn metadata(&mut self, selection: Selection, object: Capability) -> Result<Metadata, Failure> {
        if !self.permits(selection, object) {
            return Err(Failure::Denied);
        }
        let mut store = self.0.borrow_mut();
        store.lookups.push(object.object);
        Metadata::new("Résumé🙂.bin", store.bytes.len() as u32)
    }
    fn read(
        &mut self,
        selection: Selection,
        object: Capability,
        offset: u32,
        out: &mut [u8],
    ) -> Result<bool, Failure> {
        if !self.permits(selection, object) {
            return Err(Failure::Denied);
        }
        let mut store = self.0.borrow_mut();
        if store.blocked {
            return Ok(false);
        }
        let start = offset as usize;
        let end = start + out.len();
        out.copy_from_slice(store.bytes.get(start..end).ok_or(Failure::Invalid)?);
        store.reads.push((offset, out.len()));
        if store.revoke_during_read {
            store.valid = false;
        }
        Ok(true)
    }
    fn revoke(&mut self, _: Selection) {
        self.0.borrow_mut().revoked += 1;
    }
}
type Engine = Server<Usb, Files>;
fn engine(size: usize) -> (Engine, Rc<RefCell<Bus>>, Rc<RefCell<Store>>) {
    let bus = Rc::new(RefCell::new(Bus::default()));
    let store = Rc::new(RefCell::new(Store {
        valid: true,
        allowed: true,
        blocked: false,
        revoke_during_read: false,
        bytes: (0..size).map(|i| (i % 251) as u8).collect(),
        lookups: vec![],
        reads: vec![],
        revoked: 0,
    }));
    let server = Server::new(
        Usb(bus.clone()),
        Files(store.clone()),
        SCOPE,
        &[FILE],
        1_000_000,
    )
    .unwrap();
    (server, bus, store)
}
fn command(op: u16, transaction: u32, parameters: &[u32]) -> Vec<u8> {
    let mut bytes = vec![0; 12 + parameters.len() * 4];
    Header {
        length: bytes.len() as u32,
        kind: Kind::Command,
        code: op,
        transaction,
    }
    .encode(&mut bytes)
    .unwrap();
    for (out, value) in bytes[12..].chunks_exact_mut(4).zip(parameters) {
        out.copy_from_slice(&value.to_le_bytes());
    }
    bytes
}
fn queue(bus: &Rc<RefCell<Bus>>, op: u16, transaction: u32, parameters: &[u32]) {
    bus.borrow_mut()
        .input
        .push_back(command(op, transaction, parameters));
}
fn run(server: &mut Engine, now: u64) {
    for _ in 0..64 {
        if server.poll(now, 16).unwrap() == 0 {
            return;
        }
    }
    panic!("engine did not yield");
}
fn open(server: &mut Engine, bus: &Rc<RefCell<Bus>>) {
    queue(bus, 0x1002, 0, &[1]);
    run(server, 1);
    assert_eq!(response(bus).0, 0x2001);
    bus.borrow_mut().output.clear();
}
fn response(bus: &Rc<RefCell<Bus>>) -> (u16, Option<u32>) {
    let bus = bus.borrow();
    let bytes = &bus.output.last().unwrap().0;
    let h = Header::decode(bytes, u32::MAX).unwrap();
    assert_eq!(h.kind, Kind::Response);
    (
        h.code,
        bytes
            .get(12..16)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap())),
    )
}
fn containers(bus: &Rc<RefCell<Bus>>) -> Vec<Vec<u8>> {
    let mut result = Vec::new();
    let mut current = Vec::new();
    for (bytes, end) in &bus.borrow().output {
        current.extend_from_slice(bytes);
        if *end {
            result.push(std::mem::take(&mut current));
        }
    }
    assert!(current.is_empty());
    result
}

#[test]
fn info_and_sessions_use_real_container_layout_and_no_implicit_file_access() {
    let (mut server, bus, store) = engine(42);
    queue(&bus, 0x1001, 0, &[]);
    run(&mut server, 1);
    let c = containers(&bus);
    let h = Header::decode(&c[0], 4096).unwrap();
    assert_eq!((h.kind, h.code, h.transaction), (Kind::Data, 0x1001, 0));
    assert_eq!(h.length as usize, c[0].len());
    assert_eq!(&c[0][12..20], &[100, 0, 6, 0, 0, 0, 100, 0]);
    assert!(store.borrow().lookups.is_empty());
    bus.borrow_mut().output.clear();
    queue(&bus, 0x1004, 1, &[]);
    run(&mut server, 2);
    assert_eq!(response(&bus).0, 0x2003);
    queue(&bus, 0x1002, 0, &[1]);
    run(&mut server, 2);
    assert_eq!(response(&bus).0, 0x2001);
    queue(&bus, 0x1002, 0, &[9]);
    run(&mut server, 2);
    assert_eq!(response(&bus), (0x201e, Some(1)));
    queue(&bus, 0x1003, 1, &[]);
    run(&mut server, 3);
    assert_eq!(response(&bus).0, 0x2001);
    queue(&bus, 0x1004, 2, &[]);
    run(&mut server, 4);
    assert_eq!(response(&bus).0, 0x2003);
}

#[test]
fn selection_is_flat_read_only_and_does_not_expose_source_namespace() {
    let (mut server, bus, store) = engine(12345);
    open(&mut server, &bus);
    queue(&bus, 0x1004, 1, &[]);
    run(&mut server, 2);
    let c = containers(&bus);
    assert_eq!(&c[0][12..], &[1, 0, 0, 0, 1, 0, 1, 0]);
    bus.borrow_mut().output.clear();
    queue(&bus, 0x1005, 2, &[mtp::STORAGE_ID]);
    run(&mut server, 3);
    let c = containers(&bus);
    assert_eq!(&c[0][12..18], &[1, 0, 1, 0, 1, 0]);
    assert_eq!(u64::from_le_bytes(c[0][18..26].try_into().unwrap()), 12345);
    bus.borrow_mut().output.clear();
    queue(&bus, 0x1007, 3, &[u32::MAX, 0, 0]);
    run(&mut server, 4);
    let c = containers(&bus);
    assert_eq!(&c[0][12..], &[1, 0, 0, 0, 1, 0, 0, 0]);
    for (tx, op, p, code) in [
        (4, 0x1008, vec![100], 0x2009),
        (5, 0x1007, vec![mtp::STORAGE_ID, 0, 100], 0x2009),
        (6, 0x1005, vec![9], 0x2008),
        (7, 0x1007, vec![u32::MAX, 0x3001, 0], 0x2014),
        (8, 0x100b, vec![1, 0], 0x2005),
        (9, 0x100d, vec![], 0x2005),
    ] {
        queue(&bus, op, tx, &p);
        run(&mut server, tx as u64 + 1);
        assert_eq!(response(&bus).0, code);
    }
    assert_eq!(store.borrow().lookups, vec![100]);
    assert!(store.borrow().reads.is_empty());
}

#[test]
fn object_info_has_standard_offsets_and_only_sanitized_basename() {
    let (mut server, bus, _) = engine(700);
    open(&mut server, &bus);
    queue(&bus, 0x1008, 1, &[1]);
    run(&mut server, 2);
    let c = containers(&bus);
    let payload = &c[0][12..];
    assert_eq!(u32::from_le_bytes(payload[8..12].try_into().unwrap()), 700);
    assert_eq!(&payload[38..52], &[0; 14]);
    let units = usize::from(payload[52]);
    let name: Vec<u16> = payload[53..53 + units * 2]
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect();
    assert_eq!(name.last(), Some(&0));
    assert_eq!(
        String::from_utf16(&name[..name.len() - 1]).unwrap(),
        "Résumé🙂.bin"
    );
    assert_eq!(&payload[53 + units * 2..], &[0, 0, 0]);
    for name in [
        "../secret",
        "/vault",
        "C:\\private",
        "..",
        "hidden\0file",
        "a\nname",
    ] {
        assert!(Metadata::new(name, 1).is_err());
    }
}

#[test]
fn object_and_partial_object_stream_across_chunks_without_extra_headers() {
    let (mut server, bus, store) = engine(10_000);
    open(&mut server, &bus);
    queue(&bus, 0x1009, 1, &[1]);
    run(&mut server, 2);
    let c = containers(&bus);
    assert_eq!(c.len(), 2);
    assert_eq!(Header::decode(&c[0], u32::MAX).unwrap().length, 10_012);
    assert_eq!(&c[0][12..], store.borrow().bytes.as_slice());
    assert_eq!(
        bus.borrow()
            .output
            .iter()
            .map(|(b, e)| (b.len(), *e))
            .collect::<Vec<_>>(),
        vec![(4096, false), (4096, false), (1820, true), (12, true)]
    );
    assert_eq!(
        store.borrow().reads,
        vec![(0, 4084), (4084, 4096), (8180, 1820)]
    );
    bus.borrow_mut().output.clear();
    queue(&bus, 0x101b, 2, &[1, 9990, 99]);
    run(&mut server, 3);
    let c = containers(&bus);
    assert_eq!(&c[0][12..], &store.borrow().bytes[9990..]);
    assert_eq!(response(&bus), (0x2001, Some(10)));
    bus.borrow_mut().output.clear();
    queue(&bus, 0x101b, 3, &[1, 10000, 20]);
    run(&mut server, 4);
    assert_eq!(containers(&bus)[0].len(), 12);
    assert_eq!(response(&bus), (0x2001, Some(0)));
    queue(&bus, 0x101b, 4, &[1, 10001, 20]);
    run(&mut server, 5);
    assert_eq!(response(&bus).0, 0x201d);
}

#[test]
fn fragmented_commands_and_backpressure_do_not_duplicate_private_reads() {
    let (mut server, bus, store) = engine(30);
    open(&mut server, &bus);
    for byte in command(0x1009, 1, &[1]) {
        bus.borrow_mut().input.push_back(vec![byte]);
    }
    store.borrow_mut().blocked = true;
    run(&mut server, 2);
    assert!(bus.borrow().output.is_empty());
    assert!(server.busy());
    store.borrow_mut().blocked = false;
    bus.borrow_mut().blocked = true;
    run(&mut server, 3);
    assert_eq!(store.borrow().reads, vec![(0, 30)]);
    run(&mut server, 4);
    assert_eq!(store.borrow().reads, vec![(0, 30)]);
    bus.borrow_mut().blocked = false;
    run(&mut server, 5);
    assert_eq!(response(&bus).0, 0x2001);
    assert_eq!(store.borrow().reads.len(), 1);
}

#[test]
fn cancel_fences_staged_data_and_replay_cannot_reopen_its_transaction() {
    let (mut server, bus, store) = engine(9000);
    open(&mut server, &bus);
    queue(&bus, 0x1009, 1, &[1]);
    assert_eq!(server.poll(2, 2), Ok(2));
    assert!(bus.borrow().output.is_empty());
    assert_eq!(store.borrow().reads.len(), 1);
    assert_eq!(server.cancel(9), Err(Failure::Stale));
    server.cancel(1).unwrap();
    assert!(!server.busy());
    assert_eq!(server.next_deadline_us(), None);
    assert_eq!(bus.borrow().cancelled, vec![1]);
    queue(&bus, 0x1009, 1, &[1]);
    run(&mut server, 3);
    assert_eq!(response(&bus).0, 0x2004);
    assert_eq!(store.borrow().reads.len(), 1);
    bus.borrow_mut().output.clear();
    queue(&bus, 0x1006, 2, &[u32::MAX, 0, 0]);
    run(&mut server, 4);
    assert_eq!(response(&bus), (0x2001, Some(1)));
    assert_eq!(containers(&bus).len(), 1);
}

#[test]
fn revocation_before_transmit_or_during_read_never_sends_cached_bytes() {
    for during in [false, true] {
        let (mut server, bus, store) = engine(8000);
        open(&mut server, &bus);
        queue(&bus, 0x1009, 1, &[1]);
        if during {
            store.borrow_mut().revoke_during_read = true;
            assert_eq!(server.poll(2, 16), Err(Failure::Denied));
        } else {
            server.poll(2, 2).unwrap();
            store.borrow_mut().allowed = false;
            assert_eq!(server.poll(3, 16), Err(Failure::Denied));
        }
        assert!(bus.borrow().output.is_empty());
        assert!(!server.active());
        assert_eq!(bus.borrow().stopped, 1);
        assert_eq!(store.borrow().revoked, 1);
        drop(server);
        assert_eq!(bus.borrow().stopped, 1);
    }
}

#[test]
fn malformed_input_and_partial_header_deadline_stop_without_file_io() {
    for bytes in [
        vec![0xff; 12],
        vec![12, 0, 0, 0, 2, 0, 9, 0x10, 1, 0, 0, 0],
        vec![36, 0, 0, 0, 1, 0, 9, 0x10, 1, 0, 0, 0],
    ] {
        let (mut server, bus, store) = engine(5);
        bus.borrow_mut().input.push_back(bytes);
        assert_eq!(server.poll(1, 16), Err(Failure::Invalid));
        assert_eq!(bus.borrow().stopped, 1);
        assert!(store.borrow().lookups.is_empty());
    }
    let (mut server, bus, _) = engine(5);
    bus.borrow_mut().input.push_back(vec![16, 0]);
    server.poll(1, 16).unwrap();
    assert_eq!(server.next_deadline_us(), Some(1_000_001));
    assert_eq!(server.poll(1_000_001, 16), Err(Failure::Timeout));
    assert!(!server.active());
}

#[test]
fn transfer_deadline_retires_transport_and_memory_budget_is_explicit() {
    let (mut server, bus, _) = engine(5);
    open(&mut server, &bus);
    bus.borrow_mut().blocked = true;
    queue(&bus, 0x1009, 1, &[1]);
    run(&mut server, 2);
    assert_eq!(server.poll(1_000_002, 16), Err(Failure::Timeout));
    assert!(!server.active());
    assert_eq!(bus.borrow().stopped, 1);
    assert_eq!(server.next_deadline_us(), None);
    assert!(std::mem::size_of::<Engine>() <= 8192);
}

#[test]
fn class_control_validates_interface_direction_and_cancel_transaction_payload() {
    use gen_connectivity::mtp::ControlRequest;
    let (mut server, bus, _) = engine(9000);
    open(&mut server, &bus);
    let status = ControlRequest {
        request_type: 0xa1,
        request: 0x67,
        value: 0,
        interface: 2,
        length: 4,
    };
    let mut output = [0xa5; 8];
    assert_eq!(server.control(2, status, &[], &mut output), Ok(4));
    assert_eq!(&output[..4], &[4, 0, 1, 0x20]);
    queue(&bus, 0x1009, 1, &[1]);
    server.poll(2, 2).unwrap();
    server.control(2, status, &[], &mut output).unwrap();
    assert_eq!(&output[..4], &[4, 0, 0x19, 0x20]);
    let cancel = ControlRequest {
        request_type: 0x21,
        request: 0x64,
        value: 0,
        interface: 2,
        length: 6,
    };
    assert_eq!(
        server.control(3, cancel, &[1, 0x40, 1, 0, 0, 0], &mut output),
        Err(Failure::Invalid)
    );
    assert_eq!(
        server.control(2, cancel, &[0, 0x40, 1, 0, 0, 0], &mut output),
        Err(Failure::Invalid)
    );
    assert!(server.busy());
    server
        .control(2, cancel, &[1, 0x40, 1, 0, 0, 0], &mut output)
        .unwrap();
    assert_eq!(server.control(2, status, &[], &mut output), Ok(4));
    assert_eq!(&output[..4], &[4, 0, 1, 0x20]);
    assert_eq!(
        server.control(
            2,
            ControlRequest {
                request_type: 0x21,
                ..status
            },
            &[],
            &mut output
        ),
        Err(Failure::Unsupported)
    );
    let reset = ControlRequest {
        request_type: 0x21,
        request: 0x66,
        value: 0,
        interface: 2,
        length: 0,
    };
    server.control(2, reset, &[], &mut output).unwrap();
    assert_eq!(bus.borrow().resets, 1);
    queue(&bus, 0x1004, 2, &[]);
    run(&mut server, 3);
    assert_eq!(response(&bus).0, 0x2003);
}

#[test]
fn host_can_cancel_at_every_fragment_of_a_command_without_executing_it() {
    for prefix in 1..16 {
        let (mut server, bus, store) = engine(20);
        open(&mut server, &bus);
        let bytes = command(0x1009, 1, &[1]);
        bus.borrow_mut().input.push_back(bytes[..prefix].to_vec());
        run(&mut server, 2);
        assert!(server.busy());
        if prefix >= 12 {
            assert_eq!(server.cancel(8), Err(Failure::Stale));
        }
        server.cancel(1).unwrap();
        assert!(!server.busy());
        assert_eq!(server.next_deadline_us(), None);
        assert!(store.borrow().reads.is_empty());
        assert!(store.borrow().lookups.is_empty());
        queue(&bus, 0x1009, 1, &[1]);
        run(&mut server, 3);
        assert_eq!(response(&bus).0, 0x2004);
        queue(&bus, 0x1006, 2, &[u32::MAX, 0, 0]);
        run(&mut server, 4);
        assert_eq!(response(&bus), (0x2001, Some(1)));
    }
}

#[test]
fn already_buffered_next_command_is_visible_to_the_idle_supervisor() {
    let (mut server, bus, _) = engine(20);
    open(&mut server, &bus);
    let mut bytes = command(0x1004, 1, &[]);
    bytes.extend_from_slice(&command(0x1004, 2, &[]));
    bus.borrow_mut().input.push_back(bytes);
    // Tolerate an eager host sequentially, without requiring a fresh RX IRQ.
    assert_eq!(server.poll(2, 4), Ok(4));
    assert!(bus.borrow().input.is_empty());
    assert!(server.busy());
    assert!(server.buffered_commands());
    assert_eq!(server.next_deadline_us(), Some(1_000_002));
    run(&mut server, 3);
    assert!(!server.busy());
    assert_eq!(containers(&bus).len(), 4);
}
