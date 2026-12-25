use ogen_t40_port::pwrap::{self, Error, RecoveryGuard, RecoveryState, Registers};

struct Bus {
    spare: u16,
    pending: Option<u16>,
    chip: u16,
    busy: bool,
    calls: usize,
    commands: Vec<(u16, u16)>,
    fail: Option<u16>,
    corrupt: bool,
}
impl Bus {
    fn new(spare: u16) -> Self {
        Self {
            spare,
            pending: None,
            chip: 0x5640,
            busy: false,
            calls: 0,
            commands: vec![],
            fail: None,
            corrupt: false,
        }
    }
}
impl Registers for Bus {
    fn read(&mut self, offset: u16) -> Result<u32, Error> {
        assert_eq!(offset, pwrap::STATUS);
        self.calls += 1;
        Ok((1 << 21) | self.pending.map_or(0, |v| (6 << 16) | u32::from(v)))
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error> {
        self.calls += 1;
        if offset == pwrap::CLEAR_VALID {
            assert_eq!(value, 1);
            self.pending = None;
            return Ok(());
        }
        assert_eq!(offset, pwrap::COMMAND);
        let register = (((value >> 16) & 0x7fff) << 1) as u16;
        if value >> 31 == 0 {
            self.pending = Some(match register {
                8 => self.chip,
                0xa08 => {
                    if self.busy {
                        0x40
                    } else {
                        0
                    }
                }
                0xa34 => self.spare,
                _ => panic!("foreign RTC read"),
            });
        } else {
            self.commands.push((register, value as u16));
            match register {
                0xa34 => self.spare = value as u16,
                0xa42 => {
                    assert_eq!(value as u16, 1);
                    if self.corrupt {
                        self.spare ^= 1;
                    }
                }
                _ => panic!("foreign RTC write"),
            }
            if self.fail == Some(register) {
                return Err(Error::Transport);
            }
        }
        Ok(())
    }
}
fn drive(g: &mut RecoveryGuard, b: &mut Bus, now: &mut u64) -> Result<RecoveryState, Error> {
    for _ in 0..9000 {
        let calls = b.calls;
        let result = g.poll(b, *now);
        assert!(
            b.calls - calls <= 2,
            "one status and at most one command per call"
        );
        *now = now.wrapping_add(1000);
        if result != Ok(RecoveryState::Pending) {
            return result;
        }
    }
    panic!("unbounded recovery transaction")
}

#[test]
fn preserves_every_unowned_bit_and_requires_owned_release_then_rearm() {
    assert!(core::mem::size_of::<RecoveryGuard>() <= 128);
    for initial in [0, 0x8543, 0xdfcf] {
        let mut bus = Bus::new(initial);
        let mut now = 0;
        let mut guard = RecoveryGuard::new(now);
        assert_eq!(guard.release(now), Err(Error::Busy));
        assert_eq!(
            drive(&mut guard, &mut bus, &mut now),
            Ok(RecoveryState::Armed)
        );
        assert_eq!(bus.spare, initial | 0x10);
        assert_eq!(bus.commands, [(0xa34, initial | 0x10), (0xa42, 1)]);
        let calls = bus.calls;
        for _ in 0..20 {
            assert_eq!(guard.poll(&mut bus, now), Ok(RecoveryState::Armed));
        }
        assert_eq!(bus.calls, calls, "no RTC polling once armed");
        guard.release(now).unwrap();
        assert_eq!(
            drive(&mut guard, &mut bus, &mut now),
            Ok(RecoveryState::Released)
        );
        assert_eq!(bus.spare, initial);
        assert_eq!(&bus.commands[2..], [(0xa34, initial), (0xa42, 1)]);
        guard.rearm(now).unwrap();
        assert_eq!(
            drive(&mut guard, &mut bus, &mut now),
            Ok(RecoveryState::Armed)
        );
        assert_eq!(bus.spare, initial | 0x10);
    }
}

#[test]
fn preexisting_or_changed_boot_requests_are_never_cleared_or_replaced() {
    for existing in [0x10, 0x20, 0x30, 0x2000, 0x2010] {
        let mut bus = Bus::new(existing);
        let mut guard = RecoveryGuard::new(0);
        assert_eq!(drive(&mut guard, &mut bus, &mut 0), Err(Error::Busy));
        assert!(bus.commands.is_empty());
    }
    let mut bus = Bus::new(0x8543);
    let mut guard = RecoveryGuard::new(0);
    let mut now = 0;
    drive(&mut guard, &mut bus, &mut now).unwrap();
    bus.spare ^= 1;
    guard.release(now).unwrap();
    assert_eq!(drive(&mut guard, &mut bus, &mut now), Err(Error::Busy));
    assert_eq!(bus.commands.len(), 2, "no clear against a changed preimage");
}

#[test]
fn identity_busy_commit_readback_and_uncertain_writes_latch_without_retry() {
    for case in 0..5 {
        let mut bus = Bus::new(0);
        match case {
            0 => bus.chip = 0x5630,
            1 => bus.busy = true,
            2 => bus.fail = Some(0xa34),
            3 => bus.fail = Some(0xa42),
            _ => bus.corrupt = true,
        }
        let mut now = 0;
        let mut guard = RecoveryGuard::new(now);
        assert!(drive(&mut guard, &mut bus, &mut now).is_err());
        let calls = bus.calls;
        assert!(guard.poll(&mut bus, now).is_err());
        assert!(guard.release(now).is_err());
        assert!(guard.rearm(now).is_err());
        assert_eq!(bus.calls, calls);
        assert_eq!(
            bus.commands.len(),
            match case {
                0 | 1 => 0,
                2 => 1,
                _ => 2,
            }
        );
    }
}

#[test]
fn deferred_channel_and_stationary_or_backward_clocks_cannot_hide_deadline() {
    let mut guard = RecoveryGuard::new(100);
    assert_eq!(guard.defer(100), Ok(RecoveryState::Pending));
    assert_eq!(guard.defer(6_500_100), Err(Error::Timeout));
    let mut bus = Bus::new(0);
    assert_eq!(guard.poll(&mut bus, 6_500_101), Err(Error::Timeout));
    assert_eq!(bus.calls, 0);
    let mut guard = RecoveryGuard::new(100);
    assert_eq!(guard.defer(99), Err(Error::Invalid));
    let mut guard = RecoveryGuard::new(0);
    for _ in 0..8192 {
        assert_eq!(guard.defer(0), Ok(RecoveryState::Pending));
    }
    assert_eq!(guard.defer(0), Err(Error::Timeout));
}

#[test]
fn counter_wrap_and_stale_response_preserve_owned_commit() {
    let mut now = u64::MAX - 2000;
    let mut guard = RecoveryGuard::new(now);
    let mut bus = Bus::new(0);
    bus.pending = Some(0xffff);
    assert_eq!(
        drive(&mut guard, &mut bus, &mut now),
        Ok(RecoveryState::Armed)
    );
    assert_eq!(bus.spare, 0x10);
    guard.release(now).unwrap();
    assert_eq!(
        drive(&mut guard, &mut bus, &mut now),
        Ok(RecoveryState::Released)
    );
}
