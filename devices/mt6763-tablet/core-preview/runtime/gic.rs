//! NS CPU0 timer composition, reusing the protocol verified on the real board.
use core::{
    arch::asm,
    sync::atomic::{AtomicU64, Ordering},
};
use gen_hal::InterruptController;
use ogen_t40_port::interrupts::{self, Error, Registers, TimerPpi};
static INTERRUPTS: AtomicU64 = AtomicU64::new(0);
pub fn interrupt_count() -> u64 {
    INTERRUPTS.load(Ordering::Relaxed)
}
pub struct Gic;
struct Mmio;
impl Registers for Mmio {
    fn distributor(&mut self, offset: u32) -> Result<u32, Error> {
        if !matches!(offset, 0 | 0xffe8) {
            return Err(Error::Transport);
        }
        Ok(unsafe { core::ptr::read_volatile((0xc000000 + offset as usize) as *const u32) })
    }
    fn read(&mut self, offset: u32) -> Result<u32, Error> {
        if !matches!(offset, 0 | 0xc | 0x14 | 0xffe8 | interrupts::CONFIG) {
            return Err(Error::Transport);
        }
        Ok(unsafe { core::ptr::read_volatile((0xc100000 + offset as usize) as *const u32) })
    }
    fn write(&mut self, offset: u32, value: u32) -> Result<(), Error> {
        if !matches!(
            offset,
            interrupts::DISABLE
                | interrupts::ENABLE
                | interrupts::CLEAR_PENDING
                | interrupts::CONFIG
        ) || (offset != interrupts::CONFIG && value != interrupts::TIMER_BIT)
        {
            return Err(Error::Transport);
        }
        unsafe {
            core::ptr::write_volatile((0xc100000 + offset as usize) as *mut u32, value);
            asm!("dsb sy", options(nostack));
        }
        Ok(())
    }
    fn priority(&mut self) -> Result<u8, Error> {
        Ok(unsafe {
            core::ptr::read_volatile((0xc100000 + interrupts::PRIORITY as usize) as *const u8)
        })
    }
    fn set_priority(&mut self, value: u8) -> Result<(), Error> {
        unsafe {
            core::ptr::write_volatile(
                (0xc100000 + interrupts::PRIORITY as usize) as *mut u8,
                value,
            );
            asm!("dsb sy", options(nostack));
        }
        Ok(())
    }
}
impl InterruptController for Gic {
    const NAME: &'static str = "GICv3 / native NS CPU0";
    unsafe fn init() -> Result<(), &'static str> {
        let mut sre: u64;
        let mpidr: u64;
        unsafe {
            asm!("mrs {}, icc_sre_el1",out(reg)sre,options(nomem,nostack));
            asm!("msr icc_sre_el1, {}","isb",in(reg)sre|1,options(nostack));
            asm!("mrs {}, icc_sre_el1",out(reg)sre,options(nomem,nostack));
            asm!("mrs {}, mpidr_el1",out(reg)mpidr,options(nomem,nostack));
        }
        if sre & 1 == 0 {
            return Err("GIC CPU interface unavailable");
        }
        TimerPpi::prepare(&mut Mmio, mpidr).map_err(|_| "native timer PPI ownership")?;
        let control: u64;
        unsafe {
            asm!("mrs {}, icc_ctlr_el1",out(reg)control,options(nomem,nostack));
            asm!("msr icc_ctlr_el1, {control}","msr icc_pmr_el1, {priority}","msr icc_bpr1_el1, xzr", "msr icc_igrpen1_el1, {one}","isb",
                control=in(reg)control&!2u64,priority=in(reg)0x80u64,one=in(reg)1u64,options(nostack));
        }
        super::trace::record(0x93, super::super::HZ, sre);
        Ok(())
    }
    fn enable_spi(_: u32, _: bool) -> Result<(), &'static str> {
        Err("peripheral IRQ routing not enabled in the core preview")
    }
    fn acknowledge() -> u32 {
        let value: u64;
        unsafe {
            asm!("mrs {}, icc_iar1_el1","dsb sy",out(reg)value,options(nostack));
        }
        if value & 0xffffff == 30 {
            INTERRUPTS.fetch_add(1, Ordering::Relaxed);
        }
        value as u32
    }
    fn finish(ack: u32) {
        if ack & 0xffffff == 30 {
            #[cfg(not(feature = "development-installation"))]
            super::storage_volume::timer_progress();
        }
        if ack & 0xffffff < 1020 {
            unsafe {
                asm!("dsb sy","msr icc_eoir1_el1, {}","isb",in(reg)u64::from(ack),options(nostack));
            }
        }
    }
}
