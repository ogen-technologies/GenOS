//! Only the declared QEMU board is supported. GICv3 uses a single security
//! state; a physical tablet needs its own firmware/security-state contract.
use crate::arch::aarch64::{
    mmio::{barrier, read32, write32},
    timer::TIMER_IRQ,
};
use gen_hal::InterruptController;
#[cfg(not(feature = "gic-v3"))]
pub struct GicV2<const D: usize, const C: usize>;

#[cfg(not(feature = "gic-v3"))]
impl<const D: usize, const C: usize> InterruptController for GicV2<D, C> {
    const NAME: &'static str = "GICv2";
    unsafe fn init() -> Result<(), &'static str> {
        // SAFETY: CPU0 alone initializes mapped registers with interrupts masked.
        unsafe {
            write32(D, 0);
            write32(D + 0x80, 0);
            core::ptr::write_volatile((D + 0x400 + TIMER_IRQ as usize) as *mut u8, 0x80);
            write32(D + 0x100, 1 << TIMER_IRQ);
            write32(C + 4, 0xff);
            write32(C + 8, 0);
            write32(C, 1);
            write32(D, 1);
        }
        barrier();
        Ok(())
    }
    fn acknowledge() -> u32 {
        // SAFETY: CPU0 IRQ context, after initialization.
        unsafe { read32(C + 0xc) }
    }
    fn enable_spi(irq: u32, edge: bool) -> Result<(), &'static str> {
        // SAFETY: board-owned distributor, CPU0 after init. Validate the IRQ
        // before deriving any register offset, then route only to CPU0.
        unsafe {
            if irq < 32 || irq >= ((read32(D + 4) & 31) + 1) * 32 || irq >= 1020 {
                return Err("invalid GICv2 SPI");
            }
            let bank = irq as usize / 32 * 4;
            let bit = 1u32 << (irq % 32);
            write32(D + 0x80 + bank, read32(D + 0x80 + bank) & !bit);
            core::ptr::write_volatile((D + 0x400 + irq as usize) as *mut u8, 0x80);
            core::ptr::write_volatile((D + 0x800 + irq as usize) as *mut u8, 1);
            let config = D + 0xc00 + irq as usize / 16 * 4;
            let mask = 2u32 << ((irq % 16) * 2);
            write32(
                config,
                (read32(config) & !mask) | if edge { mask } else { 0 },
            );
            write32(D + 0x100 + bank, bit);
        }
        barrier();
        Ok(())
    }
    fn finish(ack: u32) {
        if ack & 0x3ff < 1020 {
            // SAFETY: paired with acknowledge in a non-nested IRQ.
            unsafe {
                write32(C + 0x10, ack);
            }
        }
    }
}

#[cfg(feature = "gic-v3")]
fn wait_clear(address: usize, mask: u32) -> Result<(), &'static str> {
    for _ in 0..100_000 {
        // SAFETY: callers pass a mapped GIC status register.
        if unsafe { read32(address) } & mask == 0 {
            return Ok(());
        }
        core::hint::spin_loop();
    }
    Err("GICv3 register timeout")
}

#[cfg(feature = "gic-v3")]
pub struct GicV3<const D: usize, const R: usize>;
#[cfg(feature = "gic-v3")]
impl<const D: usize, const R: usize> InterruptController for GicV3<D, R> {
    const NAME: &'static str = "GICv3";
    unsafe fn init() -> Result<(), &'static str> {
        use core::arch::asm;
        let s = R + 0x10000;
        // SAFETY: QEMU virt GICv3 CPU0, EL1, interrupts masked; register offsets
        // follow Arm IHI0069. Never applied to unverified physical hardware.
        unsafe {
            let pfr: u64;
            asm!("mrs {}, id_aa64pfr0_el1", out(reg) pfr, options(nomem, nostack));
            if (pfr >> 24) & 15 == 0 || (read32(D + 0xffe8) >> 4) & 15 != 3 {
                return Err("GICv3 hardware mismatch");
            }
            if read32(D) & (1 << 6) == 0 {
                return Err("GICv3 requires the QEMU single-security-state contract");
            }
            let mpidr: u64;
            asm!("mrs {}, mpidr_el1", out(reg) mpidr, options(nomem, nostack));
            let affinity = (mpidr as u32 & 0xffffff) | (((mpidr >> 32) as u32 & 255) << 24);
            if read32(R + 0xc) != affinity {
                return Err("GICv3 redistributor CPU mismatch");
            }
            write32(D, 1 << 6);
            wait_clear(D, 1 << 31)?;
            write32(D, (1 << 6) | (1 << 4));
            wait_clear(D, 1 << 31)?;
            write32(R + 0x14, read32(R + 0x14) & !(1 << 1));
            wait_clear(R + 0x14, 1 << 2)?;
            write32(s + 0x180, u32::MAX);
            wait_clear(R, 1 << 3)?;
            write32(s + 0x80, u32::MAX);
            write32(s + 0xd00, 0);
            core::ptr::write_volatile((s + 0x400 + TIMER_IRQ as usize) as *mut u8, 0x80);
            write32(
                s + 0xc04,
                read32(s + 0xc04) & !(2 << ((TIMER_IRQ - 16) * 2)),
            );
            write32(s + 0x280, 1 << TIMER_IRQ);
            write32(s + 0x100, 1 << TIMER_IRQ);
            let mut sre: u64;
            asm!("mrs {}, icc_sre_el1", out(reg) sre, options(nomem, nostack));
            sre |= 1;
            asm!("msr icc_sre_el1, {}", "isb", in(reg) sre, options(nostack));
            asm!("mrs {}, icc_sre_el1", out(reg) sre, options(nomem, nostack));
            if sre & 1 == 0 {
                return Err("GICv3 system register interface unavailable");
            }
            let mut control: u64;
            asm!("mrs {}, icc_ctlr_el1", out(reg) control, options(nomem, nostack));
            control &= !2; // EOImode=0: EOIR also deactivates the interrupt.
            asm!("msr icc_ctlr_el1, {control}", "msr icc_pmr_el1, {pmr}",
             "msr icc_bpr1_el1, xzr", "msr icc_igrpen0_el1, xzr",
             "msr icc_igrpen1_el1, {one}", "isb",
             control = in(reg) control, pmr = in(reg) 255u64, one = in(reg) 1u64,
             options(nostack));
            write32(D, (1 << 6) | (1 << 4) | 2);
            wait_clear(D, 1 << 31)?;
        }
        barrier();
        Ok(())
    }

    fn acknowledge() -> u32 {
        // SAFETY: called by the non-nested IRQ handler after successful init.
        unsafe {
            {
                let value: u64;
                core::arch::asm!("mrs {}, icc_iar1_el1", "dsb sy", out(reg) value, options(nostack));
                value as u32
            }
        }
    }

    fn enable_spi(irq: u32, edge: bool) -> Result<(), &'static str> {
        // SAFETY: initialized single-security-state QEMU distributor. CPU0 is
        // the sole routing target; no MMIO access is derived from an unchecked ID.
        unsafe {
            if irq < 32 || irq >= ((read32(D + 4) & 31) + 1) * 32 || irq >= 1020 {
                return Err("invalid GICv3 SPI");
            }
            let bank = irq as usize / 32 * 4;
            let bit = 1u32 << (irq % 32);
            write32(D + 0x80 + bank, read32(D + 0x80 + bank) | bit);
            core::ptr::write_volatile((D + 0x400 + irq as usize) as *mut u8, 0x80);
            let config = D + 0xc00 + irq as usize / 16 * 4;
            let mask = 2u32 << ((irq % 16) * 2);
            write32(
                config,
                (read32(config) & !mask) | if edge { mask } else { 0 },
            );
            core::ptr::write_volatile((D + 0x6000 + irq as usize * 8) as *mut u64, 0);
            write32(D + 0x100 + bank, bit);
        }
        barrier();
        wait_clear(D, 1 << 31)
    }

    fn finish(ack: u32) {
        let id = ack & 0xffffff;
        if (1020..=1023).contains(&id) {
            return;
        }
        // SAFETY: paired with acknowledge in the non-nested IRQ handler.
        unsafe {
            core::arch::asm!("dsb sy", "msr icc_eoir1_el1, {}", "isb", in(reg) ack as u64, options(nostack));
        }
    }
}
