//! Coherent checkpoint and temporary shared-rail lease. Only the observed
//! touch enable bit may change; voltage and other rails cannot be changed.
use core::{
    arch::asm,
    sync::atomic::{AtomicU32, Ordering},
};
use gen_boot::{Region, fdt::Fdt, reg64};
use ogen_t40_port::pwrap::{self, Field, Reader, TouchRail};

const GPIO: usize = 0x10005000;
const PWRAP: usize = 0x1000d000;
const BUS_MODE: usize = 0x3a0;
const BUS_MASK: u32 = 0x7700;
static CHANGED: AtomicU32 = AtomicU32::new(0);
static mut POWER: TouchRail = TouchRail::new();

fn error_code(error: pwrap::Error) -> u64 {
    match error {
        pwrap::Error::Transport => 1,
        pwrap::Error::Unavailable => 2,
        pwrap::Error::Invalid => 3,
        pwrap::Error::Busy => 4,
        pwrap::Error::Timeout => 5,
        pwrap::Error::Failed => 6,
        pwrap::Error::Identity => 7,
    }
}

pub fn validate(tree: &Fdt<'_>) -> Result<(), &'static str> {
    if reg64(
        tree.required("/pwrap@1000d000", "reg")
            .map_err(|_| "pwrap resource")?,
    )
    .map_err(|_| "pwrap resource")?
        != Region::new(PWRAP as u64, 4096).unwrap()
        || tree.required("/pwrap@1000d000", "compatible").ok() != Some(b"mediatek,pwrap\0")
        || tree.required("/touch", "vtouch-supply").ok() != Some(&[0, 0, 0, 0xb8][..])
        || tree
            .required("/mt_pmic_regulator/ldo_regulators/ldo_vldo28", "phandle")
            .ok()
            != Some(&[0, 0, 0, 0xb8][..])
    {
        return Err("exact touch power dependency");
    }
    Ok(())
}

fn read(address: usize) -> u32 {
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn gpio_write(offset: usize, value: u32) {
    unsafe {
        core::ptr::write_volatile((GPIO + offset) as *mut u32, value);
        asm!("dsb sy", options(nostack));
    }
}
fn pins(stage: u32) {
    super::trace::record(
        stage,
        u64::from(read(GPIO + BUS_MODE)),
        (u64::from(read(GPIO + 0x20)) << 32) | u64::from(read(GPIO + 0x220)),
    );
}

pub fn capture() {
    pins(0xb1);
    super::trace::record(0xb4, u64::from(read(GPIO + 0x120)), 0);
    super::trace::record(0xb0, u64::from(read(PWRAP + pwrap::STATUS as usize)), 0);
    let mut reader = Reader::default();
    for (stage, field) in [
        (0xb8, Field::ChipId),
        (0xb9, Field::TouchEnable),
        (0xba, Field::TouchActual),
        (0xbb, Field::TouchVoltage),
    ] {
        super::feed();
        let (value, error) = match reader.read(&mut Registers, &mut Clock, super::super::HZ, field)
        {
            Ok(value) => (u64::from(value), 0),
            Err(error) => (0, error_code(error)),
        };
        super::trace::record(stage, value, error);
    }
}

pub fn power_on() -> Result<(), ()> {
    let _interrupts = crate::scheduler::InterruptGuard::new();
    // Single preview CPU; no camera/autofocus driver is started. Preserve an
    // already-enabled shared rail and restore only the change owned here.
    let pointer = &raw mut POWER;
    let rail = unsafe { &mut *pointer };
    let result = rail.enable(&mut Registers, &mut Clock, super::super::HZ);
    super::trace::record(
        0xbc,
        u64::from(rail.changed()),
        result.err().map_or(0, error_code),
    );
    result.map_err(|_| ())
}

pub fn prepare_bus() -> Result<(), ()> {
    let mode = read(GPIO + BUS_MODE);
    let mut bits = 0;
    for shift in [8, 12] {
        match (mode >> shift) & 7 {
            0 => bits |= 1 << shift,
            1 => {}
            _ => return Err(()),
        }
    }
    // Original MT6763 pin descriptors establish GPIO82=SDA0 and GPIO83=SCL0,
    // function 1, atomic SET/CLR stride 4. Other pins and electrical settings
    // are untouched; only GPIO mode 0 may be taken over by this owned bus.
    CHANGED.store(bits, Ordering::Release);
    if bits != 0 {
        gpio_write(BUS_MODE + 4, bits);
    }
    pins(0xb2);
    if read(GPIO + BUS_MODE) & BUS_MASK != 0x1100 {
        return Err(());
    }
    Ok(())
}

pub fn observe_failure() {
    let mut reader = Reader::default();
    for (stage, field) in [
        (0xc9, Field::TouchEnable),
        (0xca, Field::TouchActual),
        (0xcb, Field::TouchVoltage),
    ] {
        super::feed();
        let (value, error) = match reader.read(&mut Registers, &mut Clock, super::super::HZ, field)
        {
            Ok(value) => (u64::from(value), 0),
            Err(error) => (0, error_code(error)),
        };
        super::trace::record(stage, value, error);
    }
}

pub fn finish() {
    {
        let _interrupts = crate::scheduler::InterruptGuard::new();
        let pointer = &raw mut POWER;
        let rail = unsafe { &mut *pointer };
        let result = rail.restore(&mut Registers, &mut Clock, super::super::HZ);
        super::trace::record(
            0xbd,
            u64::from(!rail.changed()),
            result.err().map_or(0, error_code),
        );
    }
    let bits = CHANGED.swap(0, Ordering::AcqRel);
    if bits != 0 {
        gpio_write(BUS_MODE + 8, bits);
    }
    super::trace::record(0xb3, u64::from(read(GPIO + BUS_MODE)), u64::from(bits));
}

struct Clock;
impl pwrap::Counter for Clock {
    fn now(&mut self) -> u64 {
        super::super::ticks()
    }
}
struct Registers;
impl pwrap::Registers for Registers {
    fn read(&mut self, offset: u16) -> Result<u32, pwrap::Error> {
        if offset != pwrap::STATUS {
            return Err(pwrap::Error::Transport);
        }
        Ok(read(PWRAP + offset as usize))
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), pwrap::Error> {
        if !matches!(
            (offset, value),
            (pwrap::CLEAR_VALID, 1)
                | (
                    pwrap::COMMAND,
                    0x00040000 | 0x08300000 | 0x08380000 | 0x09370000 | 0x88300000 | 0x88300001
                )
        ) {
            return Err(pwrap::Error::Transport);
        }
        unsafe {
            core::ptr::write_volatile((PWRAP + offset as usize) as *mut u32, value);
            asm!("dsb sy", options(nostack));
        }
        Ok(())
    }
}
