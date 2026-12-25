use ogen_t40_port::interrupts::{self, Error, Registers, TimerPpi};

struct Model {
    control: u32,
    pidr: u32,
    affinity: u32,
    waker: u32,
    busy: bool,
    priority: u8,
    config: u32,
    writes: Vec<(u32, u32)>,
}
impl Model {
    fn new() -> Self {
        Self {
            control: 0x12,
            pidr: 0x3b,
            affinity: 0,
            waker: 0,
            busy: false,
            priority: 0xa0,
            config: 0xaaaaaaaa,
            writes: vec![],
        }
    }
}
impl Registers for Model {
    fn distributor(&mut self, offset: u32) -> Result<u32, Error> {
        match offset {
            0 => Ok(self.control),
            0xffe8 => Ok(self.pidr),
            _ => panic!("unbounded distributor read"),
        }
    }
    fn read(&mut self, offset: u32) -> Result<u32, Error> {
        match offset {
            0 => Ok(if self.busy { 8 } else { 0 }),
            0xc => Ok(self.affinity),
            0x14 => Ok(self.waker),
            0xffe8 => Ok(self.pidr),
            interrupts::CONFIG => Ok(self.config),
            _ => panic!("unbounded redistributor read"),
        }
    }
    fn write(&mut self, offset: u32, value: u32) -> Result<(), Error> {
        assert!(matches!(
            offset,
            interrupts::DISABLE
                | interrupts::ENABLE
                | interrupts::CLEAR_PENDING
                | interrupts::CONFIG
        ));
        if offset != interrupts::CONFIG {
            assert_eq!(value, 1 << 30);
        } else {
            self.config = value;
        }
        self.writes.push((offset, value));
        Ok(())
    }
    fn priority(&mut self) -> Result<u8, Error> {
        Ok(self.priority)
    }
    fn set_priority(&mut self, value: u8) -> Result<(), Error> {
        self.priority = value;
        self.writes.push((interrupts::PRIORITY, u32::from(value)));
        Ok(())
    }
}

#[test]
fn native_timer_touches_only_ppi30_and_never_changes_distributor_or_secure_groups() {
    let mut model = Model::new();
    let original = model.config;
    let timer = TimerPpi::prepare(&mut model, 0x80000000).unwrap();
    assert_eq!(model.priority, 0x40);
    assert_eq!(model.config, original & !(2 << 28));
    assert_eq!(model.writes.first(), Some(&(interrupts::DISABLE, 1 << 30)));
    assert_eq!(model.writes.last(), Some(&(interrupts::ENABLE, 1 << 30)));
    timer.stop(&mut model).unwrap();
    assert_eq!(model.priority, 0xa0);
    assert_eq!(model.config, original);
    assert_eq!(model.control, 0x12);
}

#[test]
fn unsupported_identity_security_affinity_or_sleep_never_causes_a_write() {
    for change in 0..6 {
        let mut model = Model::new();
        match change {
            0 => model.pidr = 0,
            1 => model.control |= 1 << 6,
            2 => model.control &= !(1 << 4),
            3 => model.affinity = 1,
            4 => model.waker = 2,
            _ => model.control |= 1 << 31,
        }
        assert!(TimerPpi::prepare(&mut model, 0x80000000).is_err());
        assert!(model.writes.is_empty());
    }
}

#[test]
fn stuck_pending_write_does_not_enable_the_timer_or_spin_forever() {
    let mut model = Model::new();
    model.busy = true;
    assert!(matches!(
        TimerPpi::prepare(&mut model, 0x80000000),
        Err(Error::Busy)
    ));
    assert_eq!(model.writes, [(interrupts::DISABLE, 1 << 30)]);
}
