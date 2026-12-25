//! One bounded I2C/touch checkpoint after the first UI frame. Does not inject
//! uncalibrated contacts into UI. Only the proven reset output and exact RAM
//! microcode are used with a temporary lease on the established 2.8V supply.
//! No peripheral flash or uncalibrated UI input is exposed.
use core::{
    arch::asm,
    sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering},
};
use gen_boot::{Region, fdt::Fdt, reg64};
use ogen_t40_port::{
    i2c::{self, Pio},
    touch,
};
static DONE: AtomicBool = AtomicBool::new(false);
static RESET_ORIGINAL: AtomicU8 = AtomicU8::new(2);
static GATE_CHANGED: AtomicBool = AtomicBool::new(false);
static MAX_CONTACTS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static FRAME_SEEN: AtomicBool = AtomicBool::new(false);
static OPTIONAL_PROBE: AtomicBool = AtomicBool::new(false);
static MIN_X: AtomicU32 = AtomicU32::new(u32::MAX);
static MIN_Y: AtomicU32 = AtomicU32::new(u32::MAX);
static MAX_X: AtomicU32 = AtomicU32::new(0);
static MAX_Y: AtomicU32 = AtomicU32::new(0);
static mut ACTIVE: Option<Bus> = None;
const FIRMWARE: &[u8] = include_bytes!(env!("GEN_OS_TOUCH_FIRMWARE"));
const I2C: usize = 0x11007000;
const INFRA: usize = 0x10001000;
const GPIO: usize = 0x10005000;
const GATE: u32 = 1 << 11;

pub fn validate(tree: &Fdt<'_>) -> Result<(), &'static str> {
    for (path, expected) in [
        ("/infracfg_ao@10001000", INFRA),
        ("/pinctrl@10005000", GPIO),
    ] {
        let area = reg64(tree.required(path, "reg").map_err(|_| "touch resource")?)
            .map_err(|_| "touch resource")?;
        if area != Region::new(expected as u64, 4096).unwrap() {
            return Err("touch resource extent");
        }
    }
    let bus = "/i2c@11007000";
    if tree.required(bus, "compatible").ok() != Some(b"mediatek,mt6763-i2c\0")
        || tree.required(bus, "reg").ok()
            != Some(
                &[
                    0, 0, 0, 0, 0x11, 0, 0x70, 0, 0, 0, 0, 0, 0, 0, 0x10, 0, 0, 0, 0, 0, 0x11, 0,
                    1, 0, 0, 0, 0, 0, 0, 0, 0, 0x80,
                ][..],
            )
        || tree.required(bus, "clock-div").ok() != Some(&[0, 0, 0, 5][..])
        || tree.required(bus, "clocks").ok()
            != Some(&[0, 0, 0, 5, 0, 0, 0, 11, 0, 0, 0, 5, 0, 0, 0, 43][..])
        || tree.required("/i2c@11007000/cap_touch_gsl@40", "reg").ok() != Some(&[0, 0, 0, 0x40][..])
    {
        return Err("exact native I2C0/touch contract");
    }
    Ok(())
}

fn read32(address: usize) -> u32 {
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn gate_write(offset: usize) {
    // Proven original infra_i2c0 gate: ID11, bit11, SET80/CLR84/STA90.
    unsafe {
        core::ptr::write_volatile((INFRA + offset) as *mut u32, GATE);
        asm!("dsb sy", options(nostack));
    }
}
struct Registers;
impl i2c::Registers for Registers {
    fn read(&mut self, offset: u16) -> Result<u16, i2c::Error> {
        if !matches!(
            offset,
            0 | 4 | 0x0c | 0x10 | 0x14 | 0x18 | 0x1c | 0x20 | 0x24 | 0x2c | 0x30 | 0x50 | 0x6c
        ) {
            return Err(i2c::Error::Transport);
        }
        Ok(unsafe { core::ptr::read_volatile((I2C + offset as usize) as *const u16) })
    }
    fn write(&mut self, offset: u16, value: u16) -> Result<(), i2c::Error> {
        if !matches!(
            offset,
            0 | 4
                | 8
                | 0x0c
                | 0x10
                | 0x14
                | 0x18
                | 0x1c
                | 0x20
                | 0x24
                | 0x28
                | 0x2c
                | 0x38
                | 0x40
                | 0x48
                | 0x50
                | 0x6c
                | 0x70
        ) {
            return Err(i2c::Error::Transport);
        }
        unsafe {
            core::ptr::write_volatile((I2C + offset as usize) as *mut u16, value);
            asm!("dsb sy", options(nostack));
        }
        Ok(())
    }
}
struct Clock;
impl i2c::Counter for Clock {
    fn now(&mut self) -> u64 {
        super::super::ticks()
    }
}
struct Bus {
    pio: Pio,
    last: Option<i2c::Error>,
    writes: u32,
    trace_failures: bool,
}
impl Bus {
    fn new(timing: i2c::Timing, trace_failures: bool) -> Result<Self, i2c::Error> {
        Ok(Self {
            pio: Pio::init_with(&mut Registers, timing)?,
            last: None,
            writes: 0,
            trace_failures,
        })
    }
    fn failed(&mut self, error: i2c::Error, register: u8, length: usize, write: bool) {
        if self.last.is_some() {
            return;
        }
        self.last = Some(error);
        if !self.trace_failures {
            return;
        }
        use i2c::Registers as _;
        let value = |offset| u64::from(Registers.read(offset).unwrap_or(u16::MAX));
        super::trace::record(0xac, value(i2c::STATUS), value(i2c::START));
        super::trace::record(
            0xc1,
            u64::from(self.writes),
            (u64::from(write) << 63) | (u64::from(register) << 32) | length as u64,
        );
        super::trace::record(
            0xc2,
            value(i2c::CONTROL)
                | (value(i2c::DELAY) << 16)
                | (value(0x14) << 32)
                | (value(0x18) << 48),
            value(4) | (value(0x6c) << 16) | (value(i2c::TIMING) << 32) | (value(0x2c) << 48),
        );
        super::dependencies::observe_failure();
    }
}
impl touch::BootRegisters for Bus {
    fn write(&mut self, register: u8, data: &[u8]) -> Result<(), touch::Error> {
        budget()?;
        super::feed();
        self.writes = self.writes.saturating_add(1);
        self.pio
            .write(&mut Registers, &mut Clock, super::super::HZ, register, data)
            .map_err(|e| {
                self.failed(e, register, data.len(), true);
                touch::Error::Transport
            })
    }
    fn delay_ms(&mut self, milliseconds: u32) -> Result<(), touch::Error> {
        delay(milliseconds)
    }
}
fn budget() -> Result<(), touch::Error> {
    if super::super::ticks().wrapping_sub(super::super::START.load(Ordering::Relaxed))
        >= (super::super::PREVIEW_SECONDS - 6) * super::super::HZ
    {
        return Err(touch::Error::Transport);
    }
    Ok(())
}
fn delay(milliseconds: u32) -> Result<(), touch::Error> {
    let start = super::super::ticks();
    let duration = u64::from(milliseconds) * super::super::HZ / 1000;
    for i in 0..10_000_000 {
        if super::super::ticks().wrapping_sub(start) >= duration {
            return Ok(());
        }
        if i % 1024 == 0 {
            budget()?;
            super::feed();
        }
        core::hint::spin_loop();
    }
    Err(touch::Error::Transport)
}
fn hold_reset() -> Result<(), touch::Error> {
    // Exact original pin table: GPIO10 output=0x100/bit10, mode=0x310/bit8/width3.
    // Preserve mux/direction; the SET alias touches only the owned reset output.
    let mode = (read32(GPIO + 0x310) >> 8) & 7;
    let dir = (read32(GPIO) >> 10) & 1;
    super::trace::record(0xa8, mode as u64, dir as u64);
    if mode != 0 || dir != 1 {
        return Err(touch::Error::IdentityUnavailable);
    }
    let original = ((read32(GPIO + 0x100) >> 10) & 1) as u8;
    RESET_ORIGINAL.store(original, Ordering::Release);
    if original != 0 {
        unsafe {
            core::ptr::write_volatile((GPIO + 0x108) as *mut u32, 1 << 10);
            asm!("dsb sy", options(nostack));
        }
    }
    delay(100)?;
    if read32(GPIO + 0x100) & (1 << 10) != 0 {
        return Err(touch::Error::Transport);
    }
    Ok(())
}
fn release_reset() -> Result<(), touch::Error> {
    if read32(GPIO + 0x100) & (1 << 10) == 0 {
        unsafe {
            core::ptr::write_volatile((GPIO + 0x104) as *mut u32, 1 << 10);
            asm!("dsb sy", options(nostack));
        }
    }
    delay(50)?;
    if read32(GPIO + 0x100) & (1 << 10) == 0 {
        return Err(touch::Error::Transport);
    }
    Ok(())
}
impl touch::Registers for Bus {
    fn read(&mut self, register: u8, output: &mut [u8]) -> Result<(), touch::Error> {
        super::feed();
        self.pio
            .read(
                &mut Registers,
                &mut Clock,
                super::super::HZ,
                register,
                output,
            )
            .map_err(|e| {
                self.failed(e, register, output.len(), false);
                touch::Error::Transport
            })
    }
}
fn code(error: i2c::Error) -> u64 {
    match error {
        i2c::Error::Transport => 1,
        i2c::Error::Unavailable => 2,
        i2c::Error::Invalid => 3,
        i2c::Error::Busy => 4,
        i2c::Error::Timeout => 5,
        i2c::Error::Nack => 6,
        i2c::Error::Failed => 7,
    }
}

fn pulse_reset() -> Result<(), touch::Error> {
    // GPIO10 is already validated and exclusively held by this preview.
    // Do not overwrite RESET_ORIGINAL when starting an independent case.
    for offset in [0x108, 0x104] {
        unsafe {
            core::ptr::write_volatile((GPIO + offset) as *mut u32, 1 << 10);
            asm!("dsb sy", options(nostack));
        }
        delay(20)?;
    }
    Ok(())
}

const CASES: [(i2c::Timing, touch::TestOrder); 4] = [
    (i2c::Timing::Conservative, touch::TestOrder::ReadWriteRead),
    (i2c::Timing::Original400k, touch::TestOrder::ReadWriteRead),
    (i2c::Timing::Conservative, touch::TestOrder::WriteRead),
    (i2c::Timing::Original400k, touch::TestOrder::WriteRead),
];

fn transport_cases() -> Option<Bus> {
    use i2c::Registers as _;
    use touch::BootRegisters as _;
    let mut selected = None;
    let mut passed = 0u64;
    for (index, (timing, order)) in CASES.into_iter().enumerate() {
        if pulse_reset().is_err() {
            return None;
        }
        // A failed Pio is discarded, never retried. Each independent, named
        // case begins with a hardware reset and a fresh controller context.
        let mut phase = 0;
        let mut error = 0;
        let mut observed = None;
        match Bus::new(timing, false) {
            Err(e) => error = code(e),
            Ok(mut bus) => match touch::register_test(&mut bus, order) {
                Err(failure) => {
                    phase = u64::from(failure.phase);
                    error = bus.last.map_or(8, code);
                    observed = failure.observed;
                }
                Ok(()) => {
                    // Distinguish a reset-specific NACK from ordinary writes.
                    // Never mask the NACK or continue a failed loader.
                    if bus.write(0xe0, &[0x88]).and_then(|_| delay(20)).is_err() {
                        phase = 5;
                        error = bus.last.map_or(8, code);
                    } else {
                        passed |= 1 << index;
                        selected.get_or_insert(index);
                    }
                }
            },
        }
        let value = |offset| u64::from(Registers.read(offset).unwrap_or(u16::MAX));
        super::trace::record(
            0xd0 + index as u32,
            phase
                | (error << 8)
                | (u64::from(observed.unwrap_or(0)) << 16)
                | (u64::from(observed.is_some()) << 24),
            value(i2c::STATUS)
                | (value(i2c::START) << 16)
                | (value(0x30) << 32)
                | (value(i2c::CONTROL) << 48),
        );
    }
    super::trace::record(0xd4, selected.map_or(255, |v| v as u64), passed);
    let (timing, order) = CASES[selected?];
    pulse_reset().ok()?;
    let mut bus = Bus::new(timing, true).ok()?;
    touch::register_test(&mut bus, order).ok()?;
    Some(bus)
}

pub fn capture() {
    if super::usb_diag::ENABLED && !super::runtime_trial::ENABLED {
        return;
    }
    if DONE.swap(true, Ordering::AcqRel) {
        return;
    }
    super::feed();
    super::dependencies::capture();
    let original = read32(INFRA + 0x90);
    let gpio = ((read32(GPIO) >> 10) & 1)
        | (((read32(GPIO + 0x100) >> 10) & 1) << 1)
        | (((read32(GPIO + 0x200) >> 10) & 1) << 2);
    super::trace::record(0xa5, u64::from(gpio), 0);
    if original == u32::MAX {
        super::trace::record(0xa0, original as u64, original as u64);
        return;
    }
    let owned = original & GATE != 0;
    GATE_CHANGED.store(owned, Ordering::Release);
    if owned {
        gate_write(0x84);
    }
    let active = read32(INFRA + 0x90);
    super::trace::record(0xa0, original as u64, active as u64);
    if active & GATE == 0 {
        survey();
    }
    let pointer = &raw const ACTIVE;
    if unsafe { (&*pointer).is_none() } {
        finish();
    }
    super::trace::record(0xa6, read32(INFRA + 0x90) as u64, 0);
    super::feed();
}
fn survey() {
    use i2c::Registers as _;
    let control = Registers.read(i2c::CONTROL).unwrap_or(u16::MAX);
    let timing = Registers.read(i2c::TIMING).unwrap_or(u16::MAX);
    super::trace::record(0xa1, control as u64, timing as u64);
    if super::dependencies::prepare_bus().is_err() {
        super::trace::record(0xa9, 0, 9);
        return;
    }
    if hold_reset().is_err() {
        super::trace::record(0xa9, 0, 8);
        return;
    }
    if super::dependencies::power_on().is_err() {
        super::trace::record(0xa9, 0, 10);
        return;
    }
    // Exact original cold-start ordering: reset low, rail on +100ms, reset
    // high +50ms. Keep the voltage setting established by firmware unchanged.
    if delay(100).and_then(|_| release_reset()).is_err() {
        super::trace::record(0xa9, 0, 8);
        return;
    }
    let Some(mut bus) = transport_cases() else {
        super::trace::record(0xa9, 0, 11);
        return;
    };
    let mut status = [0; 4];
    match touch::Registers::read(&mut bus, 0xb0, &mut status) {
        Ok(()) => super::trace::record(0xa2, u32::from_le_bytes(status) as u64, 0),
        Err(_) => {
            super::trace::record(0xa2, 0, code(bus.last.unwrap()));
            super::trace::record(
                0xac,
                Registers.read(i2c::STATUS).unwrap_or(u16::MAX) as u64,
                Registers.read(i2c::START).unwrap_or(u16::MAX) as u64,
            );
            return;
        }
    }
    if u32::from_le_bytes(status) != touch::READY {
        super::trace::record(0xaa, FIRMWARE.len() as u64 / 8, super::super::ticks());
        if touch::load(&mut bus, FIRMWARE).is_err() {
            super::trace::record(0xab, 0, bus.last.map_or(8, code));
            return;
        }
        super::trace::record(0xab, 1, super::super::ticks());
    }
    // Frame transport depends on ready firmware, not on an optional chip-ID
    // register. Observe identity later, after the user's raw contact samples.
    match touch::Frame::read(&mut bus) {
        Ok(frame) => {
            super::input::transport_ready();
            super::input::sample(&frame);
            let count = frame.contacts().len();
            MAX_CONTACTS.store(count, Ordering::Relaxed);
            FRAME_SEEN.store(true, Ordering::Relaxed);
            bounds(&frame);
            super::trace::record(0xa4, count as u64, 0);
            unsafe {
                ACTIVE = Some(bus);
            }
        }
        Err(touch::Error::ChangedDuringRead) => unsafe {
            super::input::transport_ready();
            ACTIVE = Some(bus);
        },
        Err(_) => super::trace::record(0xa4, 0, bus.last.map_or(8, code)),
    }
}

fn bounds(frame: &touch::Frame) {
    for contact in frame.contacts() {
        MIN_X.fetch_min(u32::from(contact.x), Ordering::Relaxed);
        MIN_Y.fetch_min(u32::from(contact.y), Ordering::Relaxed);
        MAX_X.fetch_max(u32::from(contact.x), Ordering::Relaxed);
        MAX_Y.fetch_max(u32::from(contact.y), Ordering::Relaxed);
    }
}

pub fn poll() {
    if super::usb_diag::ENABLED && !super::runtime_trial::ENABLED {
        return;
    }
    // Sole supervisor owner; IRQ/service code never accesses this bus.
    let pointer = &raw mut ACTIVE;
    let active = unsafe { &mut *pointer };
    if let Some(bus) = active.as_mut() {
        match touch::Frame::read(bus) {
            Ok(frame) => {
                super::input::sample(&frame);
                bounds(&frame);
                let count = frame.contacts().len();
                if !FRAME_SEEN.swap(true, Ordering::Relaxed)
                    || count > MAX_CONTACTS.load(Ordering::Relaxed)
                {
                    MAX_CONTACTS.store(count, Ordering::Relaxed);
                    super::trace::record(0xa4, count as u64, 0);
                }
            }
            Err(touch::Error::ChangedDuringRead) => {}
            Err(_) => {
                super::input::unavailable();
                super::trace::record(0xa4, 0, bus.last.map_or(8, code));
                *active = None;
            }
        }
        if active.is_some()
            && super::super::ticks().wrapping_sub(super::super::START.load(Ordering::Relaxed))
                > 25 * super::super::HZ
            && !OPTIONAL_PROBE.swap(true, Ordering::Relaxed)
        {
            let bus = active.as_mut().unwrap();
            match touch::probe(bus) {
                Ok(value) => {
                    super::trace::record(0xa3, value.chip_id as u64, value.heartbeat as u64)
                }
                Err(_) => super::trace::record(0xa3, 0, bus.last.map_or(8, code)),
            }
            if bus.last.is_some() {
                *active = None;
            }
        }
    }
}
pub fn finish() {
    super::input::unavailable();
    unsafe {
        ACTIVE = None;
    }
    let reset = RESET_ORIGINAL.swap(2, Ordering::AcqRel);
    if reset <= 1 && (read32(GPIO + 0x100) >> 10) & 1 != u32::from(reset) {
        unsafe {
            core::ptr::write_volatile(
                (GPIO + if reset == 1 { 0x104 } else { 0x108 }) as *mut u32,
                1 << 10,
            );
            asm!("dsb sy", options(nostack));
        }
    }
    if GATE_CHANGED.swap(false, Ordering::AcqRel) {
        gate_write(0x80);
    }
    super::dependencies::finish();
    super::trace::record(
        0xbf,
        MAX_CONTACTS.load(Ordering::Relaxed) as u64,
        u64::from(FRAME_SEEN.load(Ordering::Relaxed)),
    );
    if MIN_X.load(Ordering::Relaxed) != u32::MAX {
        super::trace::record(
            0xbe,
            (u64::from(MIN_X.load(Ordering::Relaxed)) << 32)
                | u64::from(MIN_Y.load(Ordering::Relaxed)),
            (u64::from(MAX_X.load(Ordering::Relaxed)) << 32)
                | u64::from(MAX_Y.load(Ordering::Relaxed)),
        );
    }
    super::trace::record(
        0xa6,
        read32(INFRA + 0x90) as u64,
        ((read32(GPIO + 0x100) >> 10) & 1) as u64,
    );
}
