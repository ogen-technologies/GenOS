use ogen_t40_port::usb_diag::{
    Control, Error, Milestone, QMU_GLOBAL, Registers, disabled_qmu_global, recover_phy,
};
use std::collections::{BTreeMap, VecDeque};
struct Bus {
    mac: BTreeMap<u16, u32>,
    phy: BTreeMap<u16, u32>,
    fifo: VecDeque<u8>,
    out: Vec<u8>,
    writes: Vec<(u16, u32)>,
    phy_writes: Vec<(u16, u32)>,
    delays: Vec<u32>,
    checkpoints: Vec<(Milestone, u16, u32)>,
    stuck: bool,
    global_stuck: bool,
    rx_release_pending: bool,
}
impl Bus {
    fn new() -> Self {
        Self {
            mac: [(0x6c, 0x1900), (0x60, 0x80), (0xb00, 0x10001)].into(),
            phy: [0x818, 0x81c, 0x820, 0x868, 0x86c]
                .into_iter()
                .map(|r| (r, 0xa5a50000 | u32::from(r)))
                .collect(),
            fifo: VecDeque::new(),
            out: vec![],
            writes: vec![],
            phy_writes: vec![],
            delays: vec![],
            checkpoints: vec![],
            stuck: false,
            global_stuck: false,
            rx_release_pending: false,
        }
    }
    fn get(&self, r: u16) -> u32 {
        *self.mac.get(&r).unwrap_or(&0)
    }
    fn setup(&mut self, bytes: [u8; 8]) {
        self.fifo = bytes.into();
        self.mac.insert(0x18, 8);
        self.mac.insert(0x12, 1);
        self.out.clear();
    }
}
impl Registers for Bus {
    fn read8(&mut self, r: u16) -> Result<u8, Error> {
        Ok(if r == 0x20 {
            self.fifo.pop_front().ok_or(Error::Packet)?
        } else {
            self.get(r) as u8
        })
    }
    fn write8(&mut self, r: u16, v: u8) -> Result<(), Error> {
        self.writes.push((r, v.into()));
        if r == 0x20 {
            // A shared FIFO remains owned by SETUP until RXPKTRDY clears.
            if self.get(0x12) & 1 != 0 {
                return Err(Error::Packet);
            }
            self.out.push(v);
        } else if r == 0xa {
            self.mac.insert(r, self.get(r) & !u32::from(v));
        } else {
            self.mac.insert(r, v.into());
        }
        Ok(())
    }
    fn read16(&mut self, r: u16) -> Result<u16, Error> {
        Ok(self.get(r) as u16)
    }
    fn write16(&mut self, r: u16, v: u16) -> Result<(), Error> {
        self.writes.push((r, v.into()));
        if r == 0x12 {
            let mut csr = self.get(r);
            if v & 0x40 != 0 && !self.rx_release_pending {
                csr &= !1;
            }
            if v & 0x80 != 0 {
                csr &= !0x10;
            }
            if v == 0 {
                csr &= !4;
            }
            if v & 0x20 != 0 {
                csr |= 4;
            }
            csr |= u32::from(v) & 10;
            self.mac.insert(r, csr);
        } else {
            self.mac.insert(r, v.into());
        }
        Ok(())
    }
    fn read32(&mut self, r: u16) -> Result<u32, Error> {
        Ok(self.get(r))
    }
    fn write32(&mut self, r: u16, v: u32) -> Result<(), Error> {
        self.writes.push((r, v));
        if matches!(r, 0x810 | 0xa00) && v == 4 {
            if !self.stuck {
                self.mac.insert(r, 0);
            }
        } else if r != QMU_GLOBAL || !self.global_stuck {
            self.mac.insert(r, v);
        }
        Ok(())
    }
    fn phy(&mut self, r: u16) -> Result<u32, Error> {
        Ok(self.phy[&r])
    }
    fn set_phy(&mut self, r: u16, v: u32) -> Result<(), Error> {
        self.phy.insert(r, v);
        self.phy_writes.push((r, v));
        Ok(())
    }
    fn delay_us(&mut self, v: u32) {
        self.delays.push(v);
    }
    fn checkpoint(&mut self, stage: Milestone, register: u16, value: u32) {
        self.checkpoints.push((stage, register, value));
    }
}
#[test]
fn exact_lk_phy_sequence_preserves_unrelated_bits() {
    let mut bus = Bus::new();
    recover_phy(&mut bus).unwrap();
    let actual = bus
        .phy_writes
        .iter()
        .map(|(r, v)| format!("{r:04x},{v:08x}\n"))
        .collect::<String>();
    assert_eq!(actual, include_str!("../../reference/usb-phy-trace.txt"));
    assert_eq!(bus.delays, [800, 800]);
}
#[test]
fn unknown_handoff_and_active_dma_never_connect_or_program_an_address() {
    for (r, v) in [
        (0x6c, 0),
        (0x6c, 0xffff),
        (0x60, 4),
        (0xb00, 2),
        (0x204, 1),
        (0x274, 1),
    ] {
        let mut bus = Bus::new();
        bus.mac.insert(r, v);
        assert!(Control::start(&mut bus, b"public", [1; 16]).is_err());
        assert!(!bus.writes.contains(&(1, 0x40)));
        assert!(bus.phy_writes.is_empty());
        let (_, register, value) = bus.checkpoints.last().copied().unwrap();
        assert_eq!((register, value), (r, v));
        assert!(!bus.writes.iter().any(|(r, _)| matches!(*r, 0x814 | 0xa04)));
    }
}
#[test]
fn queue_stop_is_bounded_and_no_dma_can_restart() {
    let mut bus = Bus::new();
    bus.mac.insert(0x810, 0x8000);
    bus.stuck = true;
    assert!(matches!(
        Control::start(&mut bus, b"public", [1; 16]),
        Err(Error::Busy)
    ));
    assert_eq!(bus.delays.len(), 1000);
    assert!(!bus.writes.contains(&(1, 0x40)));
    let mut bus = Bus::new();
    bus.mac.insert(0x810, 0x8000);
    bus.mac.insert(0xa00, 0x8000);
    Control::start(&mut bus, b"public", [1; 16]).unwrap();
    assert_eq!(
        bus.writes
            .iter()
            .filter(|(r, _)| matches!(*r, 0x810 | 0xa00 | 0xb00))
            .copied()
            .collect::<Vec<_>>(),
        [(0x810, 4), (0xa00, 4), (0xb00, 0)]
    );
}

#[test]
fn measured_t40_handoff_preserves_non_queue_field_without_enabling_dma() {
    for inherited in [0, 0x8000] {
        for enabled in [0, 1, 0x10000, 0x10001] {
            let mut bus = Bus::new();
            bus.mac.insert(QMU_GLOBAL, inherited | enabled);
            Control::start(&mut bus, b"public", [1; 16]).unwrap();
            assert_eq!(bus.get(QMU_GLOBAL), inherited);
            let writes: Vec<_> = bus
                .writes
                .iter()
                .filter(|(r, _)| *r == QMU_GLOBAL)
                .collect();
            assert_eq!(writes.len(), usize::from(enabled != 0));
            assert!(writes.iter().all(|(_, value)| *value == inherited));
            assert!(!bus.writes.iter().any(|(r, _)| matches!(*r, 0x814 | 0xa04)));
        }
    }
    for bit in 0..32 {
        if matches!(bit, 0 | 15 | 16) {
            continue;
        }
        assert_eq!(
            disabled_qmu_global(0x8000 | (1 << bit)),
            Err(Error::Handoff)
        );
    }
    assert_eq!(disabled_qmu_global(u32::MAX), Err(Error::Handoff));
}

#[test]
fn unchanged_queue_enable_after_disable_refuses_phy_and_connection() {
    let mut bus = Bus::new();
    bus.mac.insert(QMU_GLOBAL, 0x18001);
    bus.global_stuck = true;
    assert!(matches!(
        Control::start(&mut bus, b"public", [1; 16]),
        Err(Error::Busy)
    ));
    assert!(bus.phy_writes.is_empty());
    assert!(!bus.writes.contains(&(1, 0x40)));
    assert_eq!(
        bus.checkpoints.last(),
        Some(&(Milestone::Queues, QMU_GLOBAL, 0x18001))
    );
}
#[test]
fn enumeration_delays_address_until_status_and_reset_cancels_pending_address() {
    let mut bus = Bus::new();
    let mut c = Control::start(&mut bus, b"report", [7; 16]).unwrap();
    let checkpoints = bus.checkpoints.clone();
    assert_eq!(checkpoints.last(), Some(&(Milestone::Connected, 1, 0x40)));
    bus.setup([0, 5, 5, 0, 0, 0, 0, 0]);
    c.poll(&mut bus).unwrap();
    assert_eq!(bus.get(0), 0);
    c.poll(&mut bus).unwrap();
    assert_eq!(bus.get(0), 0);
    bus.mac.insert(0x12, 0);
    c.poll(&mut bus).unwrap();
    assert_eq!(bus.get(0), 5);
    bus.setup([0, 9, 1, 0, 0, 0, 0, 0]);
    c.poll(&mut bus).unwrap();
    bus.mac.insert(0x12, 0);
    c.poll(&mut bus).unwrap();
    bus.setup([0xc0, 0x50, 0, 0, 0, 0, 32, 0]);
    c.poll(&mut bus).unwrap();
    assert!(bus.out.is_empty());
    c.poll(&mut bus).unwrap();
    assert_eq!(&bus.out[..8], b"OGENLAB1");
    bus.mac.insert(0xa, 4);
    bus.mac.insert(0x12, 0);
    c.poll(&mut bus).unwrap();
    assert_eq!(bus.get(0), 0);
    bus.setup([0, 5, 6, 0, 0, 0, 0, 0]);
    c.poll(&mut bus).unwrap();
    bus.mac.insert(0xa, 4);
    bus.mac.insert(0x12, 0);
    c.poll(&mut bus).unwrap();
    assert_eq!(bus.get(0), 0);
    bus.setup([0xc0, 0x51, 0, 0, 0, 0, 1, 0]);
    c.poll(&mut bus).unwrap();
    assert!(bus.out.is_empty());
    assert_eq!(bus.get(0x12) & 4, 4);
    assert_eq!(
        bus.checkpoints, checkpoints,
        "no drawing/observer in EP0 polling"
    );
}
#[test]
fn packets_are_incremental_and_malformed_out_never_reads_past_setup() {
    let mut bus = Bus::new();
    let mut c = Control::start(&mut bus, &[0xad; 512], [7; 16]).unwrap();
    bus.setup([0, 5, 5, 0, 0, 0, 0, 0]);
    c.poll(&mut bus).unwrap();
    bus.mac.insert(0x12, 0);
    c.poll(&mut bus).unwrap();
    bus.setup([0, 9, 1, 0, 0, 0, 0, 0]);
    c.poll(&mut bus).unwrap();
    bus.mac.insert(0x12, 0);
    c.poll(&mut bus).unwrap();
    bus.setup([0xc0, 0x51, 0, 0, 0, 0, 0, 2]);
    c.poll(&mut bus).unwrap();
    assert!(bus.out.is_empty());
    c.poll(&mut bus).unwrap();
    assert_eq!(bus.out.len(), 64);
    c.poll(&mut bus).unwrap();
    assert_eq!(bus.out.len(), 64);
    for i in 2..=8 {
        bus.mac.insert(0x12, 0);
        c.poll(&mut bus).unwrap();
        assert_eq!(bus.out.len(), i * 64);
    }
    assert_eq!(bus.get(0x12) & 8, 8);
    assert_eq!(bus.out, [0xad; 512]);
    bus.mac.insert(0x12, 1);
    bus.mac.insert(0x18, 0);
    c.poll(&mut bus).unwrap();
    bus.mac.insert(0x12, 1);
    bus.mac.insert(0x18, 65);
    bus.fifo = vec![0xff; 65].into();
    c.poll(&mut bus).unwrap();
    assert_eq!(bus.fifo.len(), 65);
    assert_eq!(bus.get(0x12) & 4, 4);
}

#[test]
fn descriptor_reply_waits_for_fifo_ownership_and_a_stuck_release_is_bounded() {
    let mut bus = Bus::new();
    let mut c = Control::start(&mut bus, b"report", [7; 16]).unwrap();
    let checkpoints = bus.checkpoints.clone();
    bus.rx_release_pending = true;
    bus.setup([0x80, 6, 0, 1, 0, 0, 64, 0]);
    c.poll(&mut bus).unwrap();
    for _ in 0..4 {
        c.poll(&mut bus).unwrap();
        assert!(bus.out.is_empty());
    }
    bus.mac.insert(0x12, 0);
    c.poll(&mut bus).unwrap();
    assert_eq!(
        bus.out,
        [18, 1, 0, 2, 0, 0, 0, 64, 9, 18, 1, 0, 0, 1, 1, 2, 3, 1]
    );
    assert_eq!(c.packets, 1);
    // Abort a second, permanently stuck release without writing a single byte.
    bus.setup([0x80, 6, 0, 1, 0, 0, 8, 0]);
    c.poll(&mut bus).unwrap();
    for _ in 0..31 {
        c.poll(&mut bus).unwrap();
    }
    assert_eq!(c.poll(&mut bus), Err(Error::Busy));
    assert!(bus.out.is_empty());
    assert_eq!(c.packets, 1);
    assert_eq!(bus.checkpoints, checkpoints);
    assert!(
        !bus.writes
            .iter()
            .any(|&(r, v)| r == 0x12 && v & 0x42 == 0x42)
    );
}

#[test]
fn reset_and_new_setup_cancel_an_in_reply_waiting_for_the_fifo() {
    for reset in [true, false] {
        let mut bus = Bus::new();
        let mut c = Control::start(&mut bus, b"report", [7; 16]).unwrap();
        bus.rx_release_pending = true;
        bus.setup([0x80, 6, 0, 1, 0, 0, 64, 0]);
        c.poll(&mut bus).unwrap();
        if reset {
            bus.mac.insert(0xa, 4);
            bus.mac.insert(0x12, 0);
            c.poll(&mut bus).unwrap();
        } else {
            // A new no-data request preempts the old descriptor response.
            bus.setup([0, 5, 9, 0, 0, 0, 0, 0]);
            bus.mac.insert(0x12, 0x11);
            bus.rx_release_pending = false;
            c.poll(&mut bus).unwrap();
            bus.mac.insert(0x12, 0);
            c.poll(&mut bus).unwrap();
            assert_eq!(bus.get(0), 9);
        }
        assert!(bus.out.is_empty());
        assert_eq!(c.packets, 0);
    }
}
