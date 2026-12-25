use ogen_t40_port::pwrap::{self, BootMode, Counter, Error, Registers};
struct Clock(u64);
impl Counter for Clock {
    fn now(&mut self) -> u64 {
        self.0 += 1000;
        self.0
    }
}
struct Bus {
    value: u16,
    chip: u16,
    valid: bool,
    response: u16,
    commands: Vec<u32>,
    busy: bool,
    fail_trigger: bool,
    corrupt: bool,
}
impl Bus {
    fn new(value: u16) -> Self {
        Self {
            value,
            chip: 0x5640,
            valid: false,
            response: 0,
            commands: vec![],
            busy: false,
            fail_trigger: false,
            corrupt: false,
        }
    }
}
impl Registers for Bus {
    fn read(&mut self, o: u16) -> Result<u32, Error> {
        assert_eq!(o, pwrap::STATUS);
        Ok(1 << 21
            | if self.valid {
                6 << 16 | u32::from(self.response)
            } else {
                0
            })
    }
    fn write(&mut self, o: u16, v: u32) -> Result<(), Error> {
        match o {
            pwrap::CLEAR_VALID => {
                assert_eq!(v, 1);
                self.valid = false;
            }
            pwrap::COMMAND => {
                self.commands.push(v);
                let addr = ((v >> 16) & 0x7fff) << 1;
                if v >> 31 == 0 {
                    self.valid = true;
                    self.response = match addr {
                        8 => self.chip,
                        0xa08 => {
                            if self.busy {
                                0x40
                            } else {
                                0
                            }
                        }
                        0xa34 => self.value,
                        _ => panic!("foreign PMIC read"),
                    };
                } else {
                    match addr {
                        0xa34 => {
                            assert_eq!(v as u16, self.value | 0x2000);
                            self.value = v as u16;
                        }
                        0xa42 => {
                            assert_eq!(v as u16, 1);
                            if self.fail_trigger {
                                return Err(Error::Transport);
                            }
                            if self.corrupt {
                                self.value ^= 1;
                            }
                        }
                        _ => panic!("foreign PMIC write"),
                    }
                }
            }
            _ => panic!("foreign WACS register"),
        }
        Ok(())
    }
}
#[test]
fn fastboot_changes_only_the_exact_spare_bit_and_commits_once() {
    let mut b = Bus::new(0x8543);
    let mut mode = BootMode::default();
    mode.request_fastboot(&mut b, &mut Clock(0), 13_000_000)
        .unwrap();
    assert_eq!(b.value, 0xa543);
    let writes = b
        .commands
        .iter()
        .filter(|c| *c >> 31 != 0)
        .copied()
        .collect::<Vec<_>>();
    assert_eq!(
        writes,
        [
            (1 << 31) | ((0xa34 >> 1) << 16) | 0xa543,
            (1 << 31) | ((0xa42 >> 1) << 16) | 1
        ]
    );
    let n = b.commands.len();
    assert_eq!(
        mode.request_fastboot(&mut b, &mut Clock(0), 13_000_000),
        Err(Error::Busy)
    );
    assert_eq!(b.commands.len(), n);
    let mut b = Bus::new(0xa543);
    BootMode::default()
        .request_fastboot(&mut b, &mut Clock(0), 13_000_000)
        .unwrap();
    assert!(b.commands.iter().all(|c| c >> 31 == 0));
}
#[test]
fn chip_busy_trigger_and_readback_failures_close_the_lease_without_a_reset_or_retry() {
    for case in 0..4 {
        let mut b = Bus::new(0x8543);
        match case {
            0 => b.chip = 0x5630,
            1 => b.busy = true,
            2 => b.fail_trigger = true,
            _ => b.corrupt = true,
        };
        let mut mode = BootMode::default();
        assert!(
            mode.request_fastboot(&mut b, &mut Clock(0), 13_000_000)
                .is_err()
        );
        if case < 2 {
            assert!(b.commands.iter().all(|c| c >> 31 == 0));
        }
        let n = b.commands.len();
        assert_eq!(
            mode.request_fastboot(&mut b, &mut Clock(0), 13_000_000),
            Err(Error::Failed)
        );
        assert_eq!(b.commands.len(), n);
    }
}
