//! Public boot-only switch/restore trial. No application, volume, GPU mapping
//! or private pixel is available. It runs inside the exclusive OVL IRQ lease.
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use ogen_t40_port::scanout::{
    observation, path,
    update::{Error, Progress, Receipt, Register, Registers, Topology, UpdateLease},
};

pub const ENABLED: bool = match option_env!("OGEN_T40_DISPLAY_UPDATE") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_DISPLAY_UPDATE_TRIAL_V1"
} else {
    b"OGEN_NATIVE_DISPLAY_UPDATE_DISABLED_V1"
};
const _: () = assert!(!ENABLED || (super::display_path::ENABLED && super::usb_diag::ENABLED));
static STARTED: AtomicBool = AtomicBool::new(false);
static STATUS_SAFE: AtomicBool = AtomicBool::new(true);
// Numeric issuance counters only, 16 bytes. No frame/content identifiers.
static ADDRESS_WRITES: AtomicU64 = AtomicU64::new(0);
static STOP_WRITES: AtomicU64 = AtomicU64::new(0);
pub(super) fn write_counts() -> [u64; 2] {
    [
        ADDRESS_WRITES.load(Ordering::Relaxed),
        STOP_WRITES.load(Ordering::Relaxed),
    ]
}
pub fn status_safe() -> bool {
    (!ENABLED || STATUS_SAFE.load(Ordering::Acquire))
        && super::gpu_scanout::status_safe()
        && super::display_stream::status_safe()
}

pub fn validate() {
    core::hint::black_box(MODE);
}
#[derive(Default)]
pub(super) struct Bus {
    pub(super) last_register: usize,
    pub(super) last_value: u32,
}
impl Registers for Bus {
    fn read(&mut self, r: Register) -> Result<u32, Error> {
        if !(ENABLED || super::native_scene::ENABLED) {
            return Err(Error::Transport);
        }
        self.last_register = r.address();
        self.last_value = unsafe { crate::arch::aarch64::mmio::read32(r.address()) };
        Ok(self.last_value)
    }
    fn write(&mut self, r: Register, v: u32) -> Result<(), Error> {
        if !(ENABLED || super::native_scene::ENABLED) || !r.writable(v) {
            return Err(Error::Transport);
        }
        self.last_register = r.address();
        self.last_value = v;
        if super::native_scene::ENABLED {
            if matches!(r, Register::Layer0 | Register::Layer3) {
                ADDRESS_WRITES.fetch_add(1, Ordering::Relaxed);
            } else if r == Register::DisplayEnable && v == 0 {
                STOP_WRITES.fetch_add(1, Ordering::Relaxed);
            }
        }
        unsafe {
            crate::arch::aarch64::mmio::write32(r.address(), v);
        }
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
}
fn settle(
    lease: &mut UpdateLease,
    bus: &mut Bus,
    frame: &mut impl FnMut() -> Result<(u32, u64), u8>,
) -> Result<Receipt, Error> {
    // Boot-only bounded observations; the state machine never waits or allocates.
    for _ in 0..8 {
        let (raw, tick) = frame().map_err(|_| Error::Frame)?;
        match lease.frame(bus, raw, tick)? {
            Progress::Pending => {}
            Progress::Resumed(receipt) => return Ok(receipt),
        }
    }
    Err(Error::Timeout)
}

fn quiesce(lease: &mut UpdateLease, bus: &mut Bus) -> Result<(), Error> {
    // Boot-only sampling; production will drive the same state from deadlines.
    // No scheduler/IRQ guard is held while observing the bounded hardware stop.
    for _ in 0..1_000_000 {
        if lease.poll_idle(bus, super::super::ticks())? {
            return Ok(());
        }
        super::feed();
        core::hint::spin_loop();
    }
    Err(Error::Timeout)
}

/// A failed cleanup suppresses CPU drawing until the independent Fastboot reset.
/// No surface is reused, unmapped or exposed to an app during this public trial.
pub fn run(
    ovl: Option<&observation::Observation>,
    path: Option<&path::Observation>,
    mut frame: impl FnMut() -> Result<(u32, u64), u8>,
) -> bool {
    if !ENABLED {
        return true;
    }
    let mut bus = Bus::default();
    let mut flags = 0u64;
    let mut receipts: [Option<Receipt>; 2] = [None; 2];
    let mut lease = None;
    let error = (|| {
        if STARTED.swap(true, Ordering::AcqRel) {
            return Err(Error::Ownership);
        }
        if super::gpu_scanout::ENABLED && !super::gpu_scanout::ready() {
            return Err(Error::Ownership);
        }
        let topology = Topology::validate(
            ovl.ok_or(Error::Configuration)?,
            path.ok_or(Error::Configuration)?,
        )?;
        let l = lease.insert(UpdateLease::new(topology, super::super::HZ / 10)?);
        flags |= 1;
        l.verify(&mut bus)?;
        flags |= 2;
        l.select_spare(&mut bus, super::super::ticks())?;
        flags |= 4;
        quiesce(l, &mut bus)?;
        flags |= 8;
        l.publish(&mut bus, super::super::ticks())?;
        receipts[0] = Some(settle(l, &mut bus, &mut frame)?);
        flags |= 16;
        l.restore_addresses(&mut bus, super::super::ticks())?;
        flags |= 32;
        quiesce(l, &mut bus)?;
        flags |= 64;
        l.publish(&mut bus, super::super::ticks())?;
        receipts[1] = Some(settle(l, &mut bus, &mut frame)?);
        flags |= 128 | 256;
        Ok::<(), Error>(())
    })()
    .err();
    let failed_register = bus.last_register;
    let failed_value = bus.last_value;
    let cleanup = (|| {
        if let Some(l) = &mut lease {
            if l.restoration_pending() {
                if l.addresses_may_have_changed() {
                    l.restore_addresses(&mut bus, super::super::ticks())?;
                    quiesce(l, &mut bus)?;
                    l.publish(&mut bus, super::super::ticks())?;
                } else {
                    l.resume_unchanged(&mut bus, super::super::ticks())?;
                }
                settle(l, &mut bus, &mut frame)?;
            }
            if !l.safe() {
                return Err(Error::Ownership);
            }
        }
        Ok::<(), Error>(())
    })()
    .err();
    let final0 = bus.read(Register::Layer0).unwrap_or(u32::MAX);
    let final3 = bus.read(Register::Layer3).unwrap_or(u32::MAX);
    let enable = bus.read(Register::DisplayEnable).unwrap_or(u32::MAX);
    let restored = cleanup.is_none()
        && lease.as_ref().is_none_or(UpdateLease::safe)
        && [final0, final3] == ogen_t40_port::scanout::update::ORIGINAL
        && enable == 1;
    if restored {
        flags |= 512;
    }
    let code = (u32::from(error.map_or(0, |e| e as u8)) << 24)
        | (u32::from(cleanup.map_or(0, |e| e as u8)) << 16)
        | (u32::from(flags == 1023) * 3);
    super::trace::record(0x340, 4, u64::from(code));
    super::trace::record(
        0x341,
        receipts[0].map_or(0, |r| u64::from(r.flow) | (u64::from(r.idle_samples) << 32)),
        receipts[1].map_or(0, |r| u64::from(r.flow) | (u64::from(r.idle_samples) << 32)),
    );
    super::trace::record(
        0x342,
        receipts[0].map_or(0, |r| r.idle_ticks | (r.elapsed_ticks << 32)),
        receipts[1].map_or(0, |r| r.idle_ticks | (r.elapsed_ticks << 32)),
    );
    super::trace::record(
        0x343,
        u64::from(final0) | (u64::from(final3) << 32),
        u64::from(enable),
    );
    super::trace::record(
        0x344,
        receipts[0].map_or(0, |r| u64::from(r.frames)),
        receipts[1].map_or(0, |r| u64::from(r.frames)),
    );
    super::trace::record(
        0x345,
        receipts[0].map_or(0, |r| r.tick),
        receipts[1].map_or(0, |r| r.tick),
    );
    super::trace::record(0x346, flags, super::super::HZ);
    super::trace::record(0x347, failed_register as u64, u64::from(failed_value));
    let safe = restored || lease.is_none();
    STATUS_SAFE.store(safe, Ordering::Release);
    safe
}
