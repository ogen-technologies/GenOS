use ogen_t40_port::{
    charger_observation::Register,
    i2c::{self, Charger, Error, Inherited, Registers},
};

#[derive(Default)]
struct Bus {
    writes: Vec<(u16, u16)>,
    reads: usize,
    status: u16,
    fifo: u16,
    byte: u16,
    fail_write: usize,
}
impl Registers for Bus {
    fn read(&mut self, at: u16) -> Result<u16, Error> {
        self.reads += 1;
        Ok(match at {
            i2c::STATUS => self.status,
            0x30 => self.fifo << 4,
            0 => self.byte,
            _ => 0,
        })
    }
    fn write(&mut self, at: u16, value: u16) -> Result<(), Error> {
        self.writes.push((at, value));
        if self.writes.len() == self.fail_write {
            Err(Error::Transport)
        } else {
            Ok(())
        }
    }
}
fn begin() -> (Charger, Bus) {
    let mut bus = Bus::default();
    let driver = Charger::init(&mut bus).unwrap();
    bus.writes.clear();
    bus.reads = 0;
    (driver, bus)
}

#[test]
fn cold_idle_adoption_requires_masked_exceptions_and_known_non_dma_state() {
    for irq_mask in (0..=15).chain(0xf8..=0xff) {
        let state = Inherited {
            start: 0,
            control: 0x3a,
            irq_mask,
            reset: 0,
        };
        assert!(state.adoptable(0x3c0));
        // Exact idle firmware image measured on this board: START bit1 is
        // not its trigger bit, and upper IRQ bits must be retained.
        assert!(Inherited { start: 2, ..state }.adoptable(0x3c0));
        for daif in [0, 0x40, 0x80, 0x300, 0x340, 0x380] {
            assert!(!state.adoptable(daif));
        }
        for bad in [
            Inherited { start: 1, ..state },
            Inherited {
                start: 0x8000,
                ..state
            },
            Inherited { reset: 1, ..state },
            Inherited {
                control: 0x3e,
                ..state
            },
            Inherited {
                control: u16::MAX,
                ..state
            },
            Inherited {
                irq_mask: 0x100,
                ..state
            },
            Inherited {
                irq_mask: u16::MAX,
                ..state
            },
        ] {
            assert!(!bad.adoptable(0x3c0));
        }
    }
    let mut bus = Bus::default();
    Charger::init(&mut bus).unwrap();
    assert!(bus.writes.starts_with(&[(8, 0), (0x50, 1)]));
    let mut failed = Bus {
        fail_write: 1,
        ..Bus::default()
    };
    assert!(matches!(Charger::init(&mut failed), Err(Error::Transport)));
    assert_eq!(failed.writes, [(8, 0)]);
}

#[test]
fn charger_is_selector_only_at_6b_and_pending_calls_never_spin() {
    let (mut driver, mut bus) = begin();
    driver.start(&mut bus, Register::Identity, 100).unwrap();
    assert_eq!(
        bus.writes,
        [
            (8, 0),
            (0xc, 0x1ff),
            (0x38, 1),
            (0x10, 0x3a),
            (4, 0xd6),
            (0x14, 1),
            (0x6c, 1),
            (0x18, 2),
            (0, 11),
            (0x24, 1)
        ]
    );
    let reads = bus.reads;
    assert_eq!(driver.poll(&mut bus, 101), Ok(None));
    assert_eq!(bus.reads, reads + 1);
    assert_eq!(bus.writes.len(), 10);
    assert_eq!(
        driver.start(&mut bus, Register::Control, 102),
        Err(Error::Busy)
    );
    bus.status = 1;
    bus.fifo = 1;
    bus.byte = 0x3c;
    let reads = bus.reads;
    assert_eq!(driver.poll(&mut bus, 103), Ok(Some(0x3c)));
    assert_eq!(bus.reads, reads + 3);
    assert_eq!(bus.writes[10], (0xc, 0x1ff));
    assert_eq!(driver.poll(&mut bus, 104), Err(Error::Invalid));
    driver.start(&mut bus, Register::Regulation, 105).unwrap();
    assert!(bus.writes.ends_with(&[(0, 4), (0x24, 1)]));
}

#[test]
fn no_partial_fifo_nack_or_reversed_clock_can_publish_a_byte() {
    for (status, fifo, byte, at, error) in [
        (3, 1, 60, 101, Error::Nack),
        (1, 0, 60, 101, Error::Transport),
        (1, 2, 60, 101, Error::Transport),
        (1, 1, 256, 101, Error::Transport),
        (1, 1, 60, 99, Error::Invalid),
    ] {
        let (mut driver, mut bus) = begin();
        driver.start(&mut bus, Register::Status, 100).unwrap();
        bus.status = status;
        bus.fifo = fifo;
        bus.byte = byte;
        assert_eq!(driver.poll(&mut bus, at), Err(error));
        let counts = (bus.reads, bus.writes.len());
        assert_eq!(driver.poll(&mut bus, at), Err(error));
        assert_eq!(
            driver.start(&mut bus, Register::Identity, at),
            Err(Error::Failed)
        );
        assert_eq!(counts, (bus.reads, bus.writes.len()));
    }
}

#[test]
fn every_setup_failure_is_terminal_without_a_second_start() {
    for write in 1..=10 {
        let (mut driver, mut bus) = begin();
        bus.fail_write = write;
        assert_eq!(
            driver.start(&mut bus, Register::Input, 0),
            Err(Error::Transport)
        );
        let counts = (bus.reads, bus.writes.len());
        assert_eq!(driver.poll(&mut bus, 1), Err(Error::Transport));
        assert_eq!(
            driver.start(&mut bus, Register::Input, 1),
            Err(Error::Failed)
        );
        assert_eq!(counts, (bus.reads, bus.writes.len()));
    }
}

#[test]
fn deadlines_and_a_frozen_counter_remain_bounded_and_counter_wrap_is_supported() {
    for frozen in [false, true] {
        let (mut driver, mut bus) = begin();
        driver.start(&mut bus, Register::Timer, 0).unwrap();
        let mut ended = false;
        for i in 0..=4096 {
            let now = if frozen { 0 } else { i * 1300 };
            match driver.poll(&mut bus, now) {
                Err(Error::Timeout) => {
                    ended = true;
                    break;
                }
                Ok(None) => {}
                _ => panic!("bad deadline result"),
            }
        }
        assert!(ended);
        assert_eq!(bus.writes.len(), 10);
    }
    let (mut driver, mut bus) = begin();
    driver
        .start(&mut bus, Register::Identity, u64::MAX - 1)
        .unwrap();
    bus.status = 1;
    bus.fifo = 1;
    bus.byte = 0x3c;
    assert_eq!(driver.poll(&mut bus, 0), Ok(Some(0x3c)));
}
