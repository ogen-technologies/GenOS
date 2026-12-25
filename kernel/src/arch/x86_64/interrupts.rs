//! Serialized CPU0 IDT/TSS and local APIC. No device owner is borrowed in IRQ.
use super::mmio::*;
use core::{
    arch::asm,
    sync::atomic::{AtomicU32, Ordering},
};
pub const APIC: usize = 0xfee0_0000;
static VECTOR: AtomicU32 = AtomicU32::new(0);
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Gate {
    low: u16,
    selector: u16,
    ist: u8,
    flags: u8,
    middle: u16,
    high: u32,
    zero: u32,
}
impl Gate {
    const EMPTY: Self = Self {
        low: 0,
        selector: 0,
        ist: 0,
        flags: 0,
        middle: 0,
        high: 0,
        zero: 0,
    };
}
#[repr(C, packed)]
struct Tss {
    reserved: u32,
    rsp: [u64; 3],
    reserved2: u64,
    ist: [u64; 7],
    reserved3: u64,
    reserved4: u16,
    iomap: u16,
}
static mut TSS: Tss = Tss {
    reserved: 0,
    rsp: [0; 3],
    reserved2: 0,
    ist: [0; 7],
    reserved3: 0,
    reserved4: 0,
    iomap: 104,
};
#[repr(C, align(16))]
struct Emergency([u8; 16384]);
static mut EMERGENCY: Emergency = Emergency([0; 16384]);
static mut IDT: [Gate; 256] = [Gate::EMPTY; 256];
static mut GDT: [u64; 7] = [
    0,
    0x00af9a000000ffff,
    0x00cf92000000ffff,
    0x00cff2000000ffff,
    0x00affa000000ffff,
    0,
    0,
];
#[repr(C, packed)]
struct Descriptor {
    limit: u16,
    address: u64,
}
unsafe extern "C" {
    static x86_vectors: [usize; 256];
    static __stack_top: u8;
}
#[unsafe(no_mangle)]
extern "C" fn x86_tables() {
    unsafe {
        let tss = &raw mut TSS as usize as u64;
        TSS.rsp[0] = &raw const __stack_top as u64;
        TSS.ist[0] = (&raw mut EMERGENCY as usize + 16384) as u64;
        GDT[5] = 103 | (tss & 0xffffff) << 16 | 0x89 << 40 | (tss & 0xff000000) << 32;
        GDT[6] = tss >> 32;
        let gdt = Descriptor {
            limit: 55,
            address: &raw const GDT as u64,
        };
        asm!("lgdt [{}]",in(reg)&gdt,options(readonly,nostack,preserves_flags));
        asm!("push 8","lea rax, [rip + 2f]","push rax","retfq","2:","mov ax, 16","mov ds, ax","mov es, ax","mov ss, ax","mov ax, 40","ltr ax",out("rax")_,options(preserves_flags));
        for i in 0..256 {
            let a = x86_vectors[i] as u64;
            IDT[i] = Gate {
                low: a as u16,
                selector: 8,
                ist: if i == 8 || i == 2 { 1 } else { 0 },
                flags: if i == 128 { 0xee } else { 0x8e },
                middle: (a >> 16) as u16,
                high: (a >> 32) as u32,
                zero: 0,
            };
        }
        let idt = Descriptor {
            limit: 4095,
            address: &raw const IDT as u64,
        };
        asm!("lidt [{}]",in(reg)&idt,options(readonly,nostack,preserves_flags));
    }
}
#[unsafe(no_mangle)]
extern "C" fn x86_user_stack(stack: u64) {
    unsafe {
        (&raw mut TSS.rsp).cast::<u64>().write_unaligned(stack);
    }
}
#[unsafe(no_mangle)]
extern "C" fn x86_dispatch(frame: &mut crate::task::Frame) -> usize {
    super::pixel_context::interrupt(frame);
    let next = dispatch(frame);
    super::pixel_context::resume(next);
    next
}
fn dispatch(frame: &mut crate::task::Frame) -> usize {
    let v = frame.registers[30] as u32;
    VECTOR.store(v, Ordering::Release);
    #[cfg(feature = "native-inference")]
    {
        crate::inference::on_entry(frame);
        if crate::inference::active() && super::user_status(frame.status) {
            if v == 130 {
                return crate::inference::syscall(frame);
            }
            if v < 32 || v == 128 {
                return crate::inference::fault(frame);
            }
        }
        if v == 130 {
            return if crate::task::handle_user_exception(frame) != 0 {
                0
            } else {
                frame as *mut _ as usize
            };
        }
    }
    if v == 128 {
        return if crate::task::handle_user_exception(frame) != 0 {
            0
        } else {
            frame as *mut _ as usize
        };
    }
    if v == 129 {
        unsafe extern "C" {
            fn scheduler_switch(frame: usize) -> usize;
        }
        return unsafe { scheduler_switch(frame as *mut _ as usize) };
    }
    if v >= 32 {
        return crate::scheduler::interrupt(frame);
    }
    if super::user_status(frame.status) {
        return if crate::task::handle_user_exception(frame) != 0 {
            0
        } else {
            frame as *mut _ as usize
        };
    }
    let address;
    unsafe {
        asm!("mov {}, cr2",out(reg)address,options(nomem,nostack,preserves_flags));
    }
    crate::fatal_exception(u64::from(v), frame.pc, address)
}
pub struct Controller;
impl gen_hal::InterruptController for Controller {
    const NAME: &'static str = "xAPIC / MSI-X";
    unsafe fn init() -> Result<(), &'static str> {
        unsafe {
            out8(0x21, 255);
            out8(0xa1, 255);
            let low: u32;
            let high: u32;
            asm!("rdmsr",in("ecx")0x1bu32,out("eax")low,out("edx")high,options(nostack));
            if high != 0 || low & (1 << 10) != 0 || low & 0xfffff000 != APIC as u32 {
                return Err("unadmitted APIC mode/base");
            }
            asm!("wrmsr",in("ecx")0x1bu32,in("eax")low|(1<<11),in("edx")0u32,options(nostack));
            write32(APIC + 0xf0, 0x100 | 255);
            write32(APIC + 0x80, 0);
            write32(APIC + 0xb0, 0);
        }
        Ok(())
    }
    fn enable_spi(irq: u32, _edge: bool) -> Result<(), &'static str> {
        if (32..=254).contains(&irq) {
            Ok(())
        } else {
            Err("unadmitted interrupt vector")
        }
    }
    fn acknowledge() -> u32 {
        VECTOR.load(Ordering::Acquire)
    }
    fn finish(irq: u32) {
        if irq != 255 {
            unsafe { write32(APIC + 0xb0, 0) }
        }
    }
}
