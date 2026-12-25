//! Diagnostic transport for virt-8.2, independent from the physical BSP.
use core::arch::asm;
use core::sync::atomic::{AtomicBool, Ordering};
use gen_boot::{Error, fdt::Fdt};

static RESET_SMC: AtomicBool = AtomicBool::new(false);

pub fn prepare_trace(_: &Fdt<'_>) -> Result<(), Error> {
    Ok(())
}

pub fn configure_reset(tree: &Fdt<'_>) -> Result<(), Error> {
    let smc = match tree.required("/psci", "method")? {
        b"smc\0" => true,
        b"hvc\0" => false,
        _ => return Err(Error::Invalid),
    };
    RESET_SMC.store(smc, Ordering::Relaxed);
    Ok(())
}

pub fn console(byte: u8) {
    unsafe {
        core::ptr::write_volatile(0x0900_0000 as *mut u32, byte as u32);
    }
}
pub fn marker(_: u32) {}
pub fn trace(_: u32, _: u64, _: u64) {}
pub fn reset() -> ! {
    unsafe {
        if RESET_SMC.load(Ordering::Relaxed) {
            asm!("smc #0", inout("x0") 0x84000009u64 => _, out("x1") _, out("x2") _, out("x3") _, options(nostack));
        } else {
            asm!("hvc #0", inout("x0") 0x84000009u64 => _, out("x1") _, out("x2") _, out("x3") _, options(nostack));
        }
    }
    loop {
        unsafe {
            asm!("wfe", options(nomem, nostack));
        }
    }
}
