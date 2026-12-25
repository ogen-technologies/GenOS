use ogen_t40_port::{
    eta6963::{Operation, Owner},
    i2c::{self, Charger, Error, Registers},
};
#[derive(Default)]
struct Bus {
    writes: Vec<(u16, u16)>,
    reads: Vec<u16>,
    status: u16,
    fifo: u16,
    fail: usize,
}
impl Registers for Bus {
    fn read(&mut self, r: u16) -> Result<u16, Error> {
        self.reads.push(r);
        Ok(match r {
            i2c::STATUS => self.status,
            0x30 => self.fifo << 4,
            _ => 0,
        })
    }
    fn write(&mut self, r: u16, v: u16) -> Result<(), Error> {
        self.writes.push((r, v));
        if self.writes.len() == self.fail {
            Err(Error::Transport)
        } else {
            Ok(())
        }
    }
}
fn begin() -> (Charger, Bus, ogen_t40_port::eta6963::Change) {
    let mut b = Bus::default();
    let d = Charger::init(&mut b).unwrap();
    b.writes.clear();
    b.reads.clear();
    let mut owner = Owner::new(
        [
            8, 11, 0x9e, 0x82, 0x89, 0x87, 0x63, 0x4c, 0xa4, 0, 0x80, 0x3c,
        ],
        0,
    )
    .unwrap();
    let Some(Operation::Write(c)) = owner.next(0).unwrap() else {
        panic!("expected disable")
    };
    (d, b, c)
}
#[test]
fn policy_write_uses_fixed_address_and_two_byte_fifo_without_blocking() {
    let (mut d, mut b, c) = begin();
    d.start_write(&mut b, c, 0).unwrap();
    assert_eq!(
        b.writes,
        [
            (8, 0),
            (0xc, 0x1ff),
            (0x38, 1),
            (0x10, 0x28),
            (0x1c, 2),
            (4, 0xd6),
            (0x14, 2),
            (0x6c, 0),
            (0x18, 1),
            (0, 1),
            (0, 11),
            (0x24, 1)
        ]
    );
    assert_eq!(d.poll_write(&mut b, 1), Ok(None));
    let n = b.reads.len();
    assert_eq!(d.poll(&mut b, 2), Err(Error::Invalid));
    assert_eq!(n, b.reads.len());
    assert_eq!(d.start_write(&mut b, c, 2), Err(Error::Busy));
    b.status = 1;
    assert_eq!(d.poll_write(&mut b, 3), Ok(Some(())));
    assert!(!b.reads.contains(&0));
    assert_eq!(b.writes.last(), Some(&(0xc, 0x1ff)));
}
#[test]
fn each_setup_or_completion_failure_is_terminal_without_replaying_a_write() {
    for fail in 1..=13 {
        let (mut d, mut b, c) = begin();
        b.fail = fail;
        if fail < 13 {
            assert_eq!(d.start_write(&mut b, c, 0), Err(Error::Transport));
        } else {
            d.start_write(&mut b, c, 0).unwrap();
            b.status = 1;
            assert_eq!(d.poll_write(&mut b, 1), Err(Error::Transport));
        }
        let counts = (b.reads.len(), b.writes.len());
        assert_eq!(d.start_write(&mut b, c, 2), Err(Error::Failed));
        assert_eq!(d.poll_write(&mut b, 2), Err(Error::Transport));
        assert_eq!(counts, (b.reads.len(), b.writes.len()));
    }
}
#[test]
fn nack_unconsumed_fifo_and_deadline_never_look_like_an_ack() {
    for (status, fifo, now, error) in [
        (3, 0, 1, Error::Nack),
        (1, 1, 1, Error::Transport),
        (0, 0, 260_000, Error::Timeout),
    ] {
        let (mut d, mut b, c) = begin();
        d.start_write(&mut b, c, 0).unwrap();
        b.status = status;
        b.fifo = fifo;
        assert_eq!(d.poll_write(&mut b, now), Err(error));
        assert!(!b.reads.contains(&0));
    }
}
