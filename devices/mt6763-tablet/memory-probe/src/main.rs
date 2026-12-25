#![no_std]
#![no_main]
//! Native diagnostic only: one CPU, no EL0, storage, IRQ, panel or PMIC setup.
use core::{
    arch::{asm, global_asm},
    panic::PanicInfo,
};
use gen_boot::{Region, fdt::Fdt};
use ogen_t40_port::{
    boot::{EntryState, Resources},
    memory::Inventory,
    paging::{self, Access, Plan, Table},
};

#[cfg(not(feature = "trace-only"))]
compile_error!("The native memory check requires the bounded trace-only reset contract");

// This diagnostic uses only trace/reset from the existing board adapter.
#[allow(dead_code)]
#[path = "../../probe.rs"]
mod board;
#[path = "../../handoff.rs"]
mod handoff;
global_asm!(".equ OGEN_TIMER_IRQ, {irq}", include_str!("../../../boot-probe/entry.S"),
            irq = const cfg!(feature = "timer-irq") as u32);
include!(concat!(env!("OUT_DIR"), "/session.rs"));
static mut TABLES: [Table; 32] = [const { Table::ZERO }; 32];
#[cfg(feature = "timer-irq")]
mod cpu_irq;
#[cfg(feature = "entropy-survey")]
mod entropy;
#[cfg(feature = "hardware-survey")]
mod hardware;
#[cfg(feature = "timer-irq")]
mod irq;

unsafe extern "C" {
    static __text_start: u8;
    static __text_end: u8;
    static __rodata_start: u8;
    static __rodata_end: u8;
    static __data_start: u8;
    static __data_end: u8;
    static __stack_guard: u8;
    static __stack_bottom: u8;
    static __stack_top: u8;
}

fn counter() -> u64 {
    let value;
    unsafe { asm!("mrs {}, cntpct_el0", out(reg) value, options(nomem, nostack)) };
    value
}

fn frequency() -> u64 {
    let value;
    unsafe { asm!("mrs {}, cntfrq_el0", out(reg) value, options(nomem, nostack)) };
    value
}

fn region(start: *const u8, end: *const u8) -> Region {
    Region::new(start as u64, end as u64 - start as u64).unwrap()
}

fn sctlr() -> u64 {
    let value;
    unsafe { asm!("mrs {}, sctlr_el1", out(reg) value, options(nomem, nostack)) };
    value
}

#[unsafe(no_mangle)]
extern "C" fn probe_main(
    address: usize,
    entry_el: u64,
    entry_sctlr: u64,
    midr: u64,
    mpidr: u64,
    entry_sre: u64,
) -> ! {
    #[cfg(not(feature = "timer-irq"))]
    let _ = entry_sre;
    let mut descriptor = [0u8; 32];
    for (index, byte) in descriptor.iter_mut().enumerate() {
        *byte = unsafe { core::ptr::read_volatile(SESSION.as_ptr().add(index)) };
    }
    let nonce = &descriptor[16..];
    board::trace(
        1,
        u64::from_le_bytes(nonce[..8].try_into().unwrap()),
        u64::from_le_bytes(nonce[8..].try_into().unwrap()),
    );
    board::trace(2, descriptor.iter().map(|&byte| u64::from(byte)).sum(), 32);
    board::trace(0x10, address as u64, entry_el);
    let hz = frequency();
    board::trace(0x12, entry_sctlr, hz);
    board::trace(0x13, sctlr(), 1);
    board::trace(0x14, midr, mpidr);
    assert_eq!(address, 0x54000000);
    let header = unsafe { core::slice::from_raw_parts(address as *const u8, 40) };
    let bytes = Fdt::size(header).unwrap();
    assert!(bytes <= 0x80000);
    let blob = unsafe { core::slice::from_raw_parts(address as *const u8, bytes) };
    let tree = Fdt::new(blob).unwrap();
    let resources = Resources::inspect(&tree).unwrap();
    EntryState {
        exception_level: (entry_el >> 2) as u8,
        sctlr: entry_sctlr,
        dtb: Region::new(address as u64, bytes as u64).unwrap(),
        timer_hz: hz,
    }
    .validate(&resources)
    .unwrap();
    board::prepare_trace(&tree).unwrap();
    board::configure_reset(&tree).unwrap();
    board::trace(0x20, address as u64, bytes as u64);
    let inventory = Inventory::inspect(blob).unwrap();
    board::trace(
        0x56,
        inventory.reservations().count() as u64,
        inventory.unresolved() as u64,
    );

    let text = region(&raw const __text_start, &raw const __text_end);
    let ro = region(&raw const __rodata_start, &raw const __rodata_end);
    let data = region(&raw const __data_start, &raw const __data_end);
    let stack = region(&raw const __stack_bottom, &raw const __stack_top);
    let guard = Region::new(&raw const __stack_guard as u64, 4096).unwrap();
    let fb = handoff::framebuffer(&tree).unwrap();
    let framebuffer = Region::new(fb.address as u64, fb.reserved_bytes as u64).unwrap();
    let mut plan = Plan::new();
    for (area, access) in [
        (text, Access::Code),
        (ro, Access::ReadOnly),
        (data, Access::Data),
        (stack, Access::Data),
        (framebuffer, Access::Framebuffer),
        (
            Region::new(address as u64, (bytes as u64 + 4095) & !4095).unwrap(),
            Access::ReadOnly,
        ),
        (handoff::trace_console(&tree).unwrap(), Access::Framebuffer),
    ] {
        plan.map(area, access).unwrap();
    }
    plan.exclude(guard).unwrap();
    plan.exclude(Region::new(0x7fef0000, 0x110000).unwrap())
        .unwrap();
    #[cfg(feature = "hardware-survey")]
    for area in hardware::regions(&tree, &resources) {
        plan.map(area, Access::Device).unwrap();
    }
    let arena = &raw mut TABLES;
    let tables = plan.build(unsafe { &mut *arena }, arena as u64).unwrap();
    let root = tables.root_address();
    let count = tables.used_pages();
    board::trace(0x50, root, count as u64);
    // Exact same activation contract exercised by mmu-test on EL1 and EL2.
    // Only the diagnostic image window and already observed firmware resources
    // are mapped; unresolved general allocations are not used as free RAM.
    unsafe {
        asm!("dsb sy", "msr mair_el1, {mair}", "msr tcr_el1, {tcr}",
             "msr ttbr0_el1, {root}", "msr ttbr1_el1, xzr", "isb",
             "tlbi vmalle1", "dsb sy", "isb", "mrs x9, sctlr_el1",
             "orr x9, x9, #1", "orr x9, x9, #4", "orr x9, x9, #0x1000",
             "orr x9, x9, #0x80000", "msr sctlr_el1, x9", "isb",
             mair=in(reg) paging::MAIR, tcr=in(reg) paging::TCR, root=in(reg) root,
             out("x9") _, options(nostack));
    }
    board::trace(0x51, sctlr(), root);
    let checks = [
        translation(text.start, 0),
        !translation(text.start, 1),
        !translation(guard.start, 0),
        !translation(framebuffer.start + framebuffer.size, 0),
        translation(framebuffer.start, 0),
        translation(framebuffer.start + framebuffer.size - 4, 0),
        translation(data.start, 1),
        !translation(text.start, 2),
        !translation(data.start, 2),
        !translation(address as u64, 1),
    ];
    let mask = checks
        .iter()
        .enumerate()
        .fold(0u64, |mask, (bit, &passed)| {
            mask | (u64::from(passed) << bit)
        });
    board::trace(0x52, mask, 0x3ff);
    assert_eq!(mask, 0x3ff);
    assert!(tables.translate(text.start).unwrap().executable);
    assert!(!tables.translate(data.start).unwrap().executable);
    let start = counter();
    while counter().wrapping_sub(start) < hz / 1000 {
        core::hint::spin_loop();
    }
    board::trace(0x54, counter().wrapping_sub(start), hz);
    board::trace(0x55, mask, count as u64);
    #[cfg(feature = "hardware-survey")]
    {
        // Access MMIO only after its explicit Device mappings are active.
        // The host model stops at the preceding memory milestone and never
        // claims to emulate these physical MediaTek controllers.
        let mut heartbeat = hardware::Heartbeat::start(&tree, hz);
        hardware::inspect_gic(&resources);
        #[cfg(feature = "timer-irq")]
        irq::run(&tree, &resources, entry_sre, mpidr, hz, &mut heartbeat);
        #[cfg(feature = "entropy-survey")]
        entropy::run(&tree, &mut heartbeat);
        heartbeat.poll();
        let start = counter();
        while counter().wrapping_sub(start) < hz * SURVEY_SECONDS {
            heartbeat.poll();
            core::hint::spin_loop();
        }
        heartbeat.completed(counter().wrapping_sub(start));
        board::trace(0x40, address as u64, entry_el);
        board::reset_with(|| heartbeat.poll());
    }
    #[cfg(not(feature = "hardware-survey"))]
    {
        board::trace(0x40, address as u64, entry_el);
        board::reset()
    }
}

fn translation(address: u64, kind: u8) -> bool {
    let value: u64;
    unsafe {
        match kind {
            0 => asm!("at s1e1r, {p}", p=in(reg) address, options(nostack)),
            1 => asm!("at s1e1w, {p}", p=in(reg) address, options(nostack)),
            2 => asm!("at s1e0r, {p}", p=in(reg) address, options(nostack)),
            _ => return false,
        }
        asm!("isb", "mrs {v}, par_el1", v=out(reg) value, options(nostack));
    }
    value & 1 == 0 && value & 0x0000_ffff_ffff_f000 == address & !4095
}

#[unsafe(no_mangle)]
extern "C" fn probe_exception(esr: u64, pc: u64) -> ! {
    board::trace(0xe1, esr, pc);
    board::reset()
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    board::trace(0x89, 0, 0);
    board::reset()
}
