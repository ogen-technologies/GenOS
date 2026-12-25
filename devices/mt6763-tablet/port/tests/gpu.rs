use ogen_t40_port::{
    gpu::{self, Register, Snapshot},
    pwrap::{self, Counter, Error},
};

#[derive(Default)]
struct Bus {
    reads: Vec<usize>,
    changing: bool,
}
impl gpu::Registers for Bus {
    fn read(&mut self, r: Register) -> u32 {
        let repeat = self.reads.contains(&r.address());
        self.reads.push(r.address());
        if self.changing && repeat {
            return 0;
        }
        match r {
            Register::PowerStatus | Register::PowerStatusSecond => 0xc0800010,
            _ => 0,
        }
    }
}
struct Pmic {
    response: Option<u16>,
    commands: Vec<u32>,
    chip: u16,
    fail: bool,
}
impl pwrap::Registers for Pmic {
    fn read(&mut self, offset: u16) -> Result<u32, Error> {
        assert_eq!(offset, pwrap::STATUS);
        if self.fail {
            return Err(Error::Transport);
        }
        Ok((1 << 21) | self.response.map_or(0, |v| (6 << 16) | u32::from(v)))
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error> {
        if offset == pwrap::COMMAND {
            assert_eq!(value >> 31, 0, "no PMIC mutation");
            self.commands.push(value);
            self.response = Some(if value == 0x40000 { self.chip } else { 3 });
        } else {
            assert_eq!((offset, value), (pwrap::CLEAR_VALID, 1));
            self.response = None;
        }
        Ok(())
    }
}
impl Default for Pmic {
    fn default() -> Self {
        Self {
            response: None,
            commands: vec![],
            chip: 0x5640,
            fail: false,
        }
    }
}
struct Clock;
impl Counter for Clock {
    fn now(&mut self) -> u64 {
        0
    }
}

#[test]
fn checkpoint_reads_only_always_on_dependencies_and_never_a_gpu_domain() {
    let mut bus = Bus::default();
    let mut pmic = Pmic::default();
    let report = Snapshot::capture(&mut bus, &mut pmic, &mut Clock, 13_000_000);
    assert_eq!(bus.reads.len(), 15);
    assert!(
        bus.reads
            .iter()
            .all(|a| (0x10000000..0x10002000).contains(a)
                || (0x10006000..0x10007000).contains(a)
                || (0x1000c000..0x1000d000).contains(a))
    );
    assert_eq!(
        pmic.commands,
        [
            8u32, 0x1146, 0x1162, 0x1160, 0xb86, 0xba2, 0xba0, 0xbc6, 0xbe2, 0xbe0
        ]
        .map(|a| (a >> 1) << 16)
    );
    assert_eq!(report.receipt(), 0x0003035f);
    assert!(report.stable);
}

#[test]
fn identity_or_transport_failure_cannot_be_mistaken_for_power_readings() {
    for (chip, fail) in [(0x5630, false), (0x5640, true)] {
        let mut pmic = Pmic {
            chip,
            fail,
            ..Pmic::default()
        };
        let report = Snapshot::capture(&mut Bus::default(), &mut pmic, &mut Clock, 13_000_000);
        assert!(report.rails[1..].iter().all(Result::is_err));
        assert_eq!(report.receipt() & 64, 0);
        assert_eq!(pmic.commands.len(), usize::from(!fail));
    }
}

#[test]
fn changed_status_is_not_a_stable_checkpoint() {
    let report = Snapshot::capture(
        &mut Bus {
            changing: true,
            ..Bus::default()
        },
        &mut Pmic::default(),
        &mut Clock,
        13_000_000,
    );
    assert!(!report.stable);
    assert_eq!(report.receipt() & 16, 0);
    let mut invalid = report;
    invalid.registers[0] = u32::MAX;
    assert_ne!(invalid.receipt() & 128, 0);
}
