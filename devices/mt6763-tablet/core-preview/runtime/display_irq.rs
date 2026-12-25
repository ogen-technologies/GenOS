//! Isolated OVL0 IRQ trial. Never selects a buffer or modifies a display layer.
use super::spi_route::{Bus, PolarityBus};
use core::{
    arch::asm,
    sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
};
use ogen_t40_port::{
    interrupts::{
        line::Line,
        polarity::Polarity,
        spi::{self, Lease, Security},
    },
    scanout::{
        frame_irq::{self, Register, Registers, Series, Source},
        observation::Observation,
    },
};

pub const ENABLED: bool = match option_env!("OGEN_T40_DISPLAY_IRQ") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
const ACTIVE: bool = ENABLED || super::native_scene::ENABLED;
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_DISPLAY_FRAME_IRQ_V1"
} else {
    b"OGEN_NATIVE_DISPLAY_FRAME_IRQ_DISABLED_V1"
};
const _: () = assert!(
    !ENABLED
        || (super::usb_diag::ENABLED
            && super::gpu_dma::CLEAR_ENABLED
            && !super::gpu_shader::ENABLED)
);
const LINE: Line = Line::Ovl0;
static OWNED: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);
static READY: AtomicBool = AtomicBool::new(false);
static RAW: AtomicU32 = AtomicU32::new(0);
static TICK: AtomicU64 = AtomicU64::new(0);
static ERROR: AtomicU32 = AtomicU32::new(0);

pub fn validate(tree: &gen_boot::fdt::Fdt<'_>) -> Result<(), &'static str> {
    core::hint::black_box(MODE);
    if !ACTIVE {
        return Ok(());
    }
    let irq = tree
        .required("/disp_ovl0@14008000", "interrupts")
        .map_err(|_| "OVL0 IRQ missing")?;
    let reg = tree
        .required("/disp_ovl0@14008000", "reg")
        .map_err(|_| "OVL0 register missing")?;
    if irq.len() != 12
        || irq
            .chunks_exact(4)
            .zip([0, 214, 8])
            .any(|(b, v)| gen_boot::be32(b) != Ok(v))
        || reg.len() != 16
        || gen_boot::reg64(reg).ok() != gen_boot::Region::new(0x14008000, 0x1000).ok()
    {
        return Err("Exact OVL0 IRQ and register required");
    }
    Ok(())
}
struct DisplayBus;
impl Registers for DisplayBus {
    fn read(&mut self, reg: Register) -> Result<u32, spi::Error> {
        if !ACTIVE || !OWNED.load(Ordering::Acquire) {
            return Err(spi::Error::Owned);
        }
        Ok(unsafe { crate::arch::aarch64::mmio::read32(0x14008000 + reg.offset()) })
    }
    fn write(&mut self, reg: Register, value: u32) -> Result<(), spi::Error> {
        if !ACTIVE || !OWNED.load(Ordering::Acquire) {
            return Err(spi::Error::Owned);
        }
        unsafe { crate::arch::aarch64::mmio::write32(0x14008000 + reg.offset(), value) };
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
}
pub fn interrupt(id: u32) -> bool {
    if !ACTIVE || id != LINE.intid() || !OWNED.load(Ordering::Acquire) {
        return false;
    }
    match frame_irq::mask_and_acknowledge(&mut DisplayBus) {
        Ok(raw) => RAW.store(raw, Ordering::Relaxed),
        Err(error) => ERROR.store(error as u32, Ordering::Relaxed),
    }
    TICK.store(super::super::ticks(), Ordering::Relaxed);
    if READY.swap(true, Ordering::Release) {
        ERROR.store(0x46, Ordering::Release);
    }
    true
}
#[derive(Default)]
struct Peripheral {
    source: Source,
    polarity: Option<Polarity>,
}
impl spi::LevelSource for Peripheral {
    fn quiesce(&mut self) -> Result<(), spi::Error> {
        // The SPI lease has now proved disabled/inactive exclusive ownership.
        OWNED.store(true, Ordering::Release);
        self.source.suspend(&mut DisplayBus)?;
        let polarity = self.polarity.insert(Polarity::new(LINE));
        polarity.configure(&mut PolarityBus::new(LINE))
    }
}

/// Persistent ownership of the same OVL0 source and mailbox used by the
/// boot harness. Frame windows are opened only after a scanout switch.
pub(super) struct Active {
    peripheral: Peripheral,
    route: Lease,
    bus: Bus,
    armed: bool,
    retiring: Option<u64>,
}
impl Active {
    pub(super) fn open() -> Result<Self, spi::Error> {
        if !super::native_scene::ENABLED || STARTED.swap(true, Ordering::AcqRel) {
            return Err(spi::Error::Owned);
        }
        let mut active = Self {
            peripheral: Peripheral::default(),
            route: Lease::new(LINE.intid(), Security::TwoWorlds)?,
            bus: Bus::new(LINE),
            armed: false,
            retiring: None,
        };
        let _guard = crate::scheduler::InterruptGuard::new();
        active
            .route
            .prepare_level(&mut active.bus, &mut active.peripheral)?;
        Ok(active)
    }

    pub(super) fn event(&mut self) -> Result<Option<(u32, u64)>, spi::Error> {
        let _guard = crate::scheduler::InterruptGuard::new();
        if ERROR.load(Ordering::Acquire) != 0 {
            return Err(spi::Error::Readback);
        }
        if !READY.swap(false, Ordering::AcqRel) {
            return Ok(None);
        }
        if !core::mem::take(&mut self.armed) {
            return Err(spi::Error::Readback);
        }
        Ok(Some((
            RAW.load(Ordering::Relaxed),
            TICK.load(Ordering::Relaxed),
        )))
    }

    pub(super) fn window(&mut self, armed: bool) -> Result<(), spi::Error> {
        if armed == self.armed {
            return Ok(());
        }
        let _guard = crate::scheduler::InterruptGuard::new();
        if ERROR.load(Ordering::Acquire) != 0 {
            return Err(spi::Error::Readback);
        }
        if armed {
            self.peripheral.source.arm(&mut DisplayBus)?;
        } else {
            let raw = self
                .peripheral
                .source
                .mask_and_acknowledge(&mut DisplayBus)?;
            if raw & frame_irq::ERRORS != 0 {
                return Err(spi::Error::Readback);
            }
            READY.store(false, Ordering::Release);
        }
        self.armed = armed;
        Ok(())
    }

    pub(super) fn retire(&mut self) -> Result<bool, spi::Error> {
        let _guard = crate::scheduler::InterruptGuard::new();
        let now = super::super::ticks();
        let Some(start) = self.retiring else {
            if self.armed {
                return Err(spi::Error::Owned);
            }
            self.route.begin_stop(&mut self.bus)?;
            self.retiring = Some(now);
            return Ok(false);
        };
        if now.saturating_sub(start) >= super::super::HZ / 10 {
            return Err(spi::Error::Busy);
        }
        if !self.route.poll_stop(&mut self.bus)? {
            return Ok(false);
        }
        if let Some(pol) = &mut self.peripheral.polarity {
            pol.restore(&mut PolarityBus::new(LINE))?;
        }
        self.peripheral.source.restore(&mut DisplayBus)?;
        OWNED.store(false, Ordering::Release);
        Ok(true)
    }
}
fn frame(peripheral: &mut Peripheral, start: u64, budget: u64) -> Result<(u32, u64), u8> {
    {
        let _guard = crate::scheduler::InterruptGuard::new();
        if ERROR.load(Ordering::Acquire) != 0 {
            return Err(0x46);
        }
        READY.store(false, Ordering::Release);
        peripheral
            .source
            .arm(&mut DisplayBus)
            .map_err(|e| e as u8)?;
    }
    // A fresh source is armed for every observation. No stale pending frame
    // can complete a newly published switch. Wait only in this bounded boot.
    for _ in 0..10_000_000 {
        if READY.load(Ordering::Acquire) {
            if ERROR.load(Ordering::Acquire) != 0 {
                return Err(0x46);
            }
            let raw = RAW.load(Ordering::Relaxed);
            if raw & frame_irq::FRAME_END == 0 || raw & frame_irq::ERRORS != 0 {
                return Err(0x45);
            }
            return Ok((raw, TICK.load(Ordering::Relaxed)));
        }
        if super::super::ticks().wrapping_sub(start) >= budget {
            return Err(0x43);
        }
        super::feed();
        core::hint::spin_loop();
    }
    Err(0x43)
}
fn sample(peripheral: &mut Peripheral, series: &mut Series) -> Result<(), u8> {
    let start = super::super::ticks();
    for _ in 0..frame_irq::TARGET {
        let (raw, tick) = frame(peripheral, start, super::super::HZ)?;
        series.sample(raw, tick).map_err(|e| e as u8)?;
    }
    Ok(())
}
pub fn run(before: Option<Observation>, path: Option<ogen_t40_port::scanout::path::Observation>) {
    run_with_stream(before, path, |_, _, _| {});
}

/// The diagnostic may keep the separately owned GPU AS powered while this
/// exclusive display lease is active. The callback cannot escape the lease.
pub(super) fn run_with_stream(
    before: Option<Observation>,
    path: Option<ogen_t40_port::scanout::path::Observation>,
    mut work: impl FnMut(
        Option<&Observation>,
        Option<&ogen_t40_port::scanout::path::Observation>,
        &mut dyn FnMut() -> Result<(u32, u64), u8>,
    ),
) {
    if !ENABLED {
        return;
    }
    let mut series = Series::default();
    let mut bus = Bus::new(LINE);
    let mut peripheral = Peripheral::default();
    let mut route = Lease::new(LINE.intid(), Security::TwoWorlds).unwrap();
    let (daif, mpidr): (u64, u64);
    unsafe {
        asm!("mrs {}, daif", out(reg) daif, options(nomem, nostack));
        asm!("mrs {}, mpidr_el1", out(reg) mpidr, options(nomem, nostack));
    }
    let admitted = daif & 0x80 == 0
        && mpidr & 0xff00ffffff == 0
        && before.as_ref().is_some_and(Observation::repeat_equal)
        && !STARTED.swap(true, Ordering::AcqRel);
    let error = if admitted {
        let prepared = {
            let _guard = crate::scheduler::InterruptGuard::new();
            route.prepare_level(&mut bus, &mut peripheral)
        };
        prepared
            .map_err(|e| e as u8)
            .and_then(|_| sample(&mut peripheral, &mut series))
            .err()
            .unwrap_or(0)
    } else {
        0x40
    };
    if error == 0 && super::display_update::ENABLED {
        let restored = super::display_update::run(before.as_ref(), path.as_ref(), || {
            frame(
                &mut peripheral,
                super::super::ticks(),
                super::super::HZ / 10,
            )
        });
        if restored {
            work(before.as_ref(), path.as_ref(), &mut || {
                frame(
                    &mut peripheral,
                    super::super::ticks(),
                    super::super::HZ / 10,
                )
            });
        }
    }
    let original_last = (bus.last_register, bus.last_value);
    let mut restore_error = 0u8;
    let mut flags = 0u64;
    let mut final_mask = u32::MAX;
    let pol_before = peripheral
        .polarity
        .as_ref()
        .and_then(Polarity::before)
        .unwrap_or(u32::MAX);
    let pol_active = peripheral
        .polarity
        .as_ref()
        .and_then(Polarity::configured)
        .unwrap_or(u32::MAX);
    if admitted {
        let _guard = crate::scheduler::InterruptGuard::new();
        let masked = if peripheral.source.saved().is_some() {
            peripheral
                .source
                .mask_and_acknowledge(&mut DisplayBus)
                .map(|_| ())
        } else {
            Ok(())
        };
        let restored = masked.and_then(|_| route.stop(&mut bus));
        if restored.is_ok() {
            flags |= 1;
        }
        let restored = restored.and_then(|_| {
            if let Some(pol) = &mut peripheral.polarity {
                pol.restore(&mut PolarityBus::new(LINE))
            } else {
                Ok(())
            }
        });
        if restored.is_ok() {
            flags |= 2;
        }
        let restored = restored.and_then(|_| peripheral.source.restore(&mut DisplayBus));
        if restored.is_ok() {
            flags |= 4;
            final_mask = DisplayBus.read(Register::Enable).unwrap_or(u32::MAX);
            OWNED.store(false, Ordering::Release);
        }
        restore_error = restored.err().map_or(0, |e| e as u8);
    }
    // After restoration, verify all configuration fields, not just INTEN.
    if let (Some(a), Some(b)) = (before, super::scanout_observation::capture())
        && a.same_configuration(&b)
        && b.repeat_equal()
    {
        flags |= 8;
    }
    let code = (u32::from(error) << 24)
        | (u32::from(restore_error) << 16)
        | (series.count << 8)
        | if flags == 15 { 3 } else { 0 };
    let last = if restore_error == 0 {
        original_last
    } else {
        (bus.last_register, bus.last_value)
    };
    super::trace::record(0x320, u64::from(code), 1);
    super::trace::record(
        0x321,
        u64::from(LINE.intid()),
        u64::from(series.raw_union) | (u64::from(peripheral.source.discarded_status()) << 32),
    );
    super::trace::record(0x322, series.first, series.last);
    super::trace::record(0x323, series.minimum, series.maximum);
    super::trace::record(
        0x324,
        u64::from(peripheral.source.saved().unwrap_or(u32::MAX))
            | (u64::from(peripheral.source.initial_status()) << 32),
        u64::from(final_mask),
    );
    super::trace::record(0x325, u64::from(pol_before), u64::from(pol_active));
    super::trace::record(0x326, u64::from(last.0), last.1);
    super::trace::record(0x327, flags, super::super::HZ);
}
