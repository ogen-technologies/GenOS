//! Recovery-on-reset while the native system owns the device. CPU0/main
//! context only; IRQs never borrow this owner or perform RTC transactions.
use super::pmic_owner::{self, Lease};
use gen_hal::power::Preparation;
use ogen_t40_port::pwrap::{self, Error, RecoveryGuard, RecoveryState};

pub const ENABLED: bool = super::system_charge::ENABLED;
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_RECOVERY_GUARD_V1"
} else {
    b"OGEN_NATIVE_RECOVERY_GUARD_DISABLED_V1"
};

struct Bus {
    argument: u32,
    original: Option<u16>,
    stage: u8,
    release: bool,
}
impl Bus {
    fn new(release: bool) -> Self {
        Self {
            argument: 0,
            original: None,
            stage: 0,
            release,
        }
    }
}
impl pwrap::Registers for Bus {
    fn read(&mut self, offset: u16) -> Result<u32, Error> {
        if offset != pwrap::STATUS {
            return Err(Error::Transport);
        }
        let value = unsafe { crate::arch::aarch64::mmio::read32(0x1000d000 + usize::from(offset)) };
        if self.argument == (0xa34 >> 1) << 16 && value >> 16 & 7 == 6 && self.stage == 0 {
            self.original = Some(value as u16);
        }
        Ok(value)
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error> {
        let read = offset == pwrap::COMMAND
            && [8u32, 0xa08, 0xa34]
                .iter()
                .any(|a| value == (*a >> 1) << 16);
        let flag = offset == pwrap::COMMAND
            && self.stage == 0
            && self.original.is_some_and(|before| {
                let after = if self.release {
                    before & !0x10
                } else {
                    before | 0x10
                };
                value == (1 << 31) | ((0xa34 >> 1) << 16) | u32::from(after)
            });
        let trigger = offset == pwrap::COMMAND
            && self.stage == 1
            && value == (1 << 31) | ((0xa42 >> 1) << 16) | 1;
        if !(read || flag || trigger || (offset == pwrap::CLEAR_VALID && value == 1)) {
            return Err(Error::Transport);
        }
        if flag || trigger {
            self.stage += 1;
        }
        if offset == pwrap::COMMAND {
            self.argument = value;
        }
        unsafe {
            crate::arch::aarch64::mmio::write32(0x1000d000 + usize::from(offset), value);
        }
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
}

struct Owner {
    guard: RecoveryGuard,
    bus: Bus,
    lease: Option<Lease>,
    release_requested: bool,
}
static mut OWNER: Option<Owner> = None;
const _: () = assert!(core::mem::size_of::<Option<Owner>>() <= 192);

impl Owner {
    fn poll(&mut self, now: u64) -> Result<RecoveryState, Error> {
        let before = self.guard.state()?;
        if before == RecoveryState::Pending {
            if self.lease.is_none() {
                self.lease = pmic_owner::take();
            }
            // No channel acquired means no access and no consumed response.
            // The guard's absolute deadline remains unchanged when deferred.
            if self.lease.is_none() {
                return self.guard.defer(now);
            }
            let state = self.guard.poll(&mut self.bus, now)?;
            if state != RecoveryState::Pending {
                self.lease = None;
                super::trace::record(0x4e0, u64::from(state == RecoveryState::Armed), now);
            }
        }
        let state = self.guard.state()?;
        if state == RecoveryState::Released && !self.release_requested {
            self.guard.rearm(now)?;
            self.bus = Bus::new(false);
        }
        self.guard.state()
    }
}

/// Sole boot CPU, before heap/storage/display/service initialization. This is
/// the only synchronous guard path; its 500ms/poll bound is in the port model.
/// Normal runtime and power preparation use one nonblocking poll per turn.
pub fn capture() -> Result<(), &'static str> {
    core::hint::black_box(MODE);
    if !ENABLED {
        return Ok(());
    }
    let slot = &raw mut OWNER;
    if unsafe { (*slot).is_some() } {
        return Err("recovery guard already owned");
    }
    let lease = pmic_owner::take().ok_or("recovery guard channel unavailable")?;
    let mut owner = Owner {
        guard: RecoveryGuard::new(super::super::ticks()),
        bus: Bus::new(false),
        lease: Some(lease),
        release_requested: false,
    };
    loop {
        match owner.poll(super::super::ticks()) {
            Ok(RecoveryState::Armed) => break,
            Ok(RecoveryState::Pending) => super::feed(),
            // An uncertain WACS response stays owned until the firmware reset.
            _ => {
                unsafe {
                    *slot = Some(owner);
                }
                return Err("recovery guard not armed");
            }
        }
    }
    unsafe {
        *slot = Some(owner);
    }
    Ok(())
}

pub fn progress() -> Result<bool, Error> {
    if !ENABLED {
        return Ok(true);
    }
    // SAFETY: CPU0/main context, no IRQ or service caller.
    let slot = &raw mut OWNER;
    let owner = unsafe { (&mut *slot).as_mut() }.ok_or(Error::Unavailable)?;
    Ok(owner.poll(super::super::ticks())? != RecoveryState::Pending)
}
pub fn armed() -> bool {
    let slot = &raw const OWNER;
    ENABLED
        && unsafe { (&*slot).as_ref() }
            .is_some_and(|owner| owner.guard.state() == Ok(RecoveryState::Armed))
}
pub fn prepare() -> Preparation {
    if !ENABLED {
        return Preparation::Ready;
    }
    let slot = &raw mut OWNER;
    let Some(owner) = (unsafe { (&mut *slot).as_mut() }) else {
        return Preparation::Failed;
    };
    owner.release_requested = true;
    match owner.guard.state() {
        Ok(RecoveryState::Armed) => {
            if owner.guard.release(super::super::ticks()).is_err() {
                return Preparation::Failed;
            }
            owner.bus = Bus::new(true);
            Preparation::Pending
        }
        Ok(RecoveryState::Released) => Preparation::Ready,
        Ok(RecoveryState::Pending) => Preparation::Pending,
        Err(_) => Preparation::Failed,
    }
}
pub fn cancel() {
    let slot = &raw mut OWNER;
    if ENABLED && let Some(owner) = unsafe { (&mut *slot).as_mut() } {
        owner.release_requested = false;
    }
}
pub fn next_deadline_us() -> Option<u64> {
    if !ENABLED {
        return None;
    }
    let slot = &raw const OWNER;
    let owner = unsafe { (&*slot).as_ref() }?;
    match owner.guard.state() {
        Ok(RecoveryState::Pending) => {
            Some(crate::arch::aarch64::timer::microseconds().saturating_add(100))
        }
        Ok(RecoveryState::Released) if !owner.release_requested => {
            Some(crate::arch::aarch64::timer::microseconds())
        }
        _ => None,
    }
}

/// Terminal diagnostic handoff only, after its GPU/charger retirement. Never
/// called from a normal frame, IRQ or power preparation. If release is uncertain
/// the caller resets without adding a competing Fastboot flag.
pub fn finish_trial() -> bool {
    if !ENABLED {
        return true;
    }
    if !super::runtime_trial::ENABLED
        || super::recovery_trial::ENABLED
        || super::runtime_trial::extended()
    {
        return false;
    }
    let began = super::super::ticks();
    for _ in 0..8192 {
        if super::super::ticks().wrapping_sub(began) >= super::super::HZ / 2 {
            return false;
        }
        match prepare() {
            Preparation::Ready => return true,
            Preparation::Failed => return false,
            Preparation::Pending => {}
        }
        if progress().is_err() {
            return false;
        }
        super::feed();
    }
    false
}
