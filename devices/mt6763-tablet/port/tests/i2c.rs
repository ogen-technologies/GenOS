use ogen_t40_port::i2c::{self, Counter, Error, Pio, Registers};
use std::collections::VecDeque;
#[derive(Default)]
struct Bus {
    writes: Vec<(u16, u16)>,
    status: u16,
    fifo: VecDeque<u16>,
    reads: usize,
}
impl Registers for Bus {
    fn read(&mut self, offset: u16) -> Result<u16, Error> {
        self.reads += 1;
        Ok(match offset {
            i2c::STATUS => self.status,
            0x30 => (self.fifo.len() as u16) << 4,
            0 => self.fifo.pop_front().ok_or(Error::Transport)?,
            _ => 0,
        })
    }
    fn write(&mut self, offset: u16, value: u16) -> Result<(), Error> {
        self.writes.push((offset, value));
        Ok(())
    }
}
struct Clock(u64);
impl Counter for Clock {
    fn now(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(1000);
        self.0
    }
}

#[test]
fn fifo_read_has_no_dma_irq_or_other_slave_and_requires_full_completion() {
    let mut bus = Bus {
        status: 1,
        fifo: VecDeque::from([1, 2, 3, 4]),
        ..Bus::default()
    };
    let mut pio = Pio::init(&mut bus).unwrap();
    bus.writes.clear();
    let mut out = [0; 4];
    pio.read(&mut bus, &mut Clock(0), 13_000_000, 0xb0, &mut out)
        .unwrap();
    assert_eq!(out, [1, 2, 3, 4]);
    assert_eq!(
        bus.writes,
        vec![
            (8, 0),
            (0xc, 0x1ff),
            (0x38, 1),
            (0x10, 0x3a),
            (4, 0x80),
            (0x14, 1),
            (0x6c, 4),
            (0x18, 2),
            (0, 0xb0),
            (0x24, 1),
            (0xc, 0x1ff)
        ]
    );
    assert_eq!(0x3a & 4, 0); // DMA stays disabled.
}
#[test]
fn nack_short_fifo_and_timeouts_clear_output_and_latch_without_retries() {
    for (status, fifo, expected) in [
        (3, vec![1, 2, 3, 4], Error::Nack),
        (1, vec![1, 2], Error::Transport),
        (0, vec![], Error::Timeout),
    ] {
        let mut bus = Bus {
            status,
            fifo: VecDeque::from(fifo),
            ..Bus::default()
        };
        let mut pio = Pio::init(&mut bus).unwrap();
        let mut output = [0xaa; 4];
        assert_eq!(
            pio.read(
                &mut bus,
                &mut Clock(u64::MAX - 1000),
                13_000_000,
                0x80,
                &mut output
            ),
            Err(expected)
        );
        assert_eq!(output, [0; 4]);
        let count = bus.reads;
        let writes = bus.writes.len();
        assert_eq!(
            pio.read(&mut bus, &mut Clock(0), 13_000_000, 0x80, &mut output),
            Err(Error::Failed)
        );
        assert_eq!((bus.reads, bus.writes.len()), (count, writes));
    }
}
#[test]
fn invalid_requests_never_touch_registers() {
    let mut bus = Bus::default();
    let mut pio = Pio::init(&mut bus).unwrap();
    let before = (bus.reads, bus.writes.len());
    for n in [0, 9, 255] {
        assert_eq!(
            pio.read(&mut bus, &mut Clock(0), 13_000_000, 0x80, &mut vec![0; n]),
            Err(Error::Invalid)
        );
    }
    assert_eq!((bus.reads, bus.writes.len()), before);
}

#[test]
fn register_write_is_fifo_only_bounded_and_latches_on_nack() {
    let mut bus = Bus {
        status: 1,
        ..Bus::default()
    };
    let mut pio = Pio::init(&mut bus).unwrap();
    bus.writes.clear();
    pio.write(&mut bus, &mut Clock(0), 13_000_000, 0xf0, &[2, 0, 0, 0])
        .unwrap();
    assert!(bus.writes.contains(&(i2c::CONTROL, 0x28)));
    assert!(bus.writes.contains(&(i2c::DELAY, 2)));
    assert!(bus.writes.contains(&(0x14, 5)));
    assert!(bus.writes.contains(&(0x18, 1)));
    assert_eq!(
        bus.writes
            .iter()
            .filter(|(r, _)| *r == 0)
            .map(|(_, v)| *v)
            .collect::<Vec<_>>(),
        vec![0xf0, 2, 0, 0, 0]
    );
    let before = bus.writes.len();
    assert_eq!(
        pio.write(&mut bus, &mut Clock(0), 13_000_000, 0xf0, &[0; 8]),
        Err(Error::Invalid)
    );
    assert_eq!(bus.writes.len(), before);
    bus.status = 3;
    assert_eq!(
        pio.write(&mut bus, &mut Clock(0), 13_000_000, 0xf0, &[2]),
        Err(Error::Nack)
    );
    let before = bus.writes.len();
    assert_eq!(
        pio.write(&mut bus, &mut Clock(0), 13_000_000, 0xf0, &[2]),
        Err(Error::Failed)
    );
    assert_eq!(bus.writes.len(), before);
}

#[test]
fn original_timing_profile_preserves_fifo_irq_and_clock_ownership_contracts() {
    let mut bus = Bus::default();
    Pio::init_with(&mut bus, i2c::Timing::Original400k).unwrap();
    for setting in [
        (0x70, 0x0404),
        (i2c::TIMING, 0x0107),
        (0x2c, 0x0012),
        (0x28, 0x1801),
        (8, 0),
        (0x48, 0),
        (i2c::CONTROL, 0x28),
    ] {
        assert!(bus.writes.contains(&setting));
    }
    assert!(bus.writes.iter().all(|(offset, _)| *offset < 0x80));
}
