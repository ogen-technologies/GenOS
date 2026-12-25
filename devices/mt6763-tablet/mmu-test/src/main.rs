#![no_std]
#![no_main]
//! Exercises real A53 translation and fault handling, in QEMU only.
use core::{
    arch::{asm, global_asm},
    fmt::Write,
    panic::PanicInfo,
    sync::atomic::{AtomicU64, Ordering},
};
use gen_boot::Region;
use ogen_t40_port::paging::{self, Access, Plan, Table};

global_asm!(include_str!("../entry.S"));
static mut TABLES: [Table; 32] = [const { Table::ZERO }; 32];
static mut NX_CODE: u32 = 0xd65f03c0; // RET: must never be executed
static mut RESUME: u64 = 0;
static EXPECTED: AtomicU64 = AtomicU64::new(0);
static EXPECTED_ADDRESS: AtomicU64 = AtomicU64::new(0);
static FAULTS: AtomicU64 = AtomicU64::new(0);
static ENTRY_EL: AtomicU64 = AtomicU64::new(0);

unsafe extern "C" {
    static __text_start: u8;
    static __text_end: u8;
    static __ro_start: u8;
    static __ro_end: u8;
    static __data_start: u8;
    static __data_end: u8;
    static __stack_guard: u8;
    static __stack_bottom: u8;
    static __stack_top: u8;
    fn probe_execute(address: u64, resume: *mut u64);
}

struct Console;
impl Write for Console {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        for byte in text.bytes() {
            // QEMU PL011, confined to this self-test executable.
            unsafe {
                for _ in 0..100_000 {
                    if core::ptr::read_volatile(0x0900_0018 as *const u32) & (1 << 5) == 0 {
                        core::ptr::write_volatile(0x0900_0000 as *mut u32, byte as u32);
                        break;
                    }
                }
            }
        }
        Ok(())
    }
}

fn region(start: *const u8, end: *const u8) -> Region {
    Region::new(start as u64, end as u64 - start as u64).unwrap()
}

#[unsafe(no_mangle)]
extern "C" fn mmu_main(entry_el: u64) -> ! {
    ENTRY_EL.store(entry_el, Ordering::Relaxed);
    let _ = writeln!(Console, "T40_MMU_SELFTEST entry_el={entry_el}");
    let text = region(&raw const __text_start, &raw const __text_end);
    let rodata = region(&raw const __ro_start, &raw const __ro_end);
    let data = region(&raw const __data_start, &raw const __data_end);
    let stack = region(&raw const __stack_bottom, &raw const __stack_top);
    let guard = Region::new(&raw const __stack_guard as u64, 4096).unwrap();
    let scanout = Region::new(0x7f14_0000, 0xdb0000).unwrap();
    let mut plan = Plan::new();
    for (area, access) in [
        (text, Access::Code),
        (rodata, Access::ReadOnly),
        (data, Access::Data),
        (stack, Access::Data),
        (scanout, Access::Framebuffer),
        (Region::new(0x0900_0000, 4096).unwrap(), Access::Device),
    ] {
        plan.map(area, access).unwrap();
    }
    plan.exclude(guard).unwrap();
    plan.exclude(Region::new(0x7fef_0000, 0x110000).unwrap())
        .unwrap();
    let arena = &raw mut TABLES;
    let address = arena as u64;
    // Sole CPU; BSS table arena belongs exclusively to this test before MMU.
    let tables = plan.build(unsafe { &mut *arena }, address).unwrap();
    let count = tables.used_pages();
    // Tables and current PC/SP are mapped at identical physical addresses;
    // firmware entry required disabled MMU/D-cache. Tables stay immutable.
    unsafe {
        asm!("dsb sy", "msr mair_el1, {mair}", "msr tcr_el1, {tcr}",
             "msr ttbr0_el1, {root}", "msr ttbr1_el1, xzr", "isb",
             "tlbi vmalle1", "dsb sy", "isb",
             "mrs x9, sctlr_el1", "orr x9, x9, #1", "orr x9, x9, #4",
             "orr x9, x9, #0x1000", "orr x9, x9, #0x80000",
             "msr sctlr_el1, x9", "isb",
             mair=in(reg) paging::MAIR, tcr=in(reg) paging::TCR, root=in(reg) tables.root_address(),
             out("x9") _, options(nostack));
    }
    let _ = writeln!(Console, "MMU4K_ON tables={count} bytes={}", count * 4096);
    for address in [scanout.start, scanout.start + scanout.size - 4] {
        assert!(translated(address, false));
        assert!(!translated(address, true));
        unsafe {
            core::ptr::write_volatile(address as *mut u32, 0x0e6e_2050);
            assert_eq!(core::ptr::read_volatile(address as *const u32), 0x0e6e_2050);
        }
    }
    for address in [
        0,
        scanout.start - 4096,
        scanout.start + scanout.size,
        0x7ff00000,
        0x7ffc0000,
        guard.start,
    ] {
        assert!(!translated(address, false));
    }
    for address in [text.start, rodata.start, data.start, stack.start] {
        assert!(translated(address, false));
        assert!(!translated(address, true));
    }
    expect_fault(1, text.start);
    unsafe {
        asm!("str xzr, [{p}]", p=in(reg) text.start, options(nostack));
    }
    assert_eq!(EXPECTED.load(Ordering::Relaxed), 0);
    expect_fault(2, guard.start);
    unsafe {
        asm!("ldr xzr, [{p}]", p=in(reg) guard.start, options(nostack));
    }
    assert_eq!(EXPECTED.load(Ordering::Relaxed), 0);
    let nx = &raw const NX_CODE as u64;
    expect_fault(3, nx);
    unsafe {
        probe_execute(nx, &raw mut RESUME);
    }
    assert_eq!(EXPECTED.load(Ordering::Relaxed), 0);
    assert_eq!(FAULTS.load(Ordering::Relaxed), 3);
    let _ = writeln!(
        Console,
        "MMU4K_PASS entry_el={entry_el} faults=3 el0=denied firmware_neighbors=unmapped"
    );
    reset();
}

fn translated(address: u64, user: bool) -> bool {
    let value: u64;
    unsafe {
        if user {
            asm!("at s1e0r, {p}", p=in(reg) address, options(nostack));
        } else {
            asm!("at s1e1r, {p}", p=in(reg) address, options(nostack));
        }
        asm!("isb", "mrs {v}, par_el1", v=out(reg) value, options(nostack));
    }
    value & 1 == 0
}

fn expect_fault(kind: u64, address: u64) {
    EXPECTED_ADDRESS.store(address, Ordering::Relaxed);
    EXPECTED.store(kind, Ordering::Relaxed);
}

#[unsafe(no_mangle)]
extern "C" fn mmu_exception(esr: u64, far: u64, pc: u64) -> u64 {
    let expected = EXPECTED.swap(0, Ordering::Relaxed);
    let class = esr >> 26;
    let code = esr & 63;
    assert_eq!(far, EXPECTED_ADDRESS.load(Ordering::Relaxed));
    let resume = match expected {
        1 if class == 0x25 && code == 0xf && esr & 64 != 0 => pc + 4,
        2 if class == 0x25 && code == 7 && esr & 64 == 0 => pc + 4,
        3 if class == 0x21 && code == 0xf => unsafe { RESUME },
        _ => panic!("unexpected fault esr={esr:#x} far={far:#x} pc={pc:#x}"),
    };
    FAULTS.fetch_add(1, Ordering::Relaxed);
    let _ = writeln!(Console, "EXPECTED_FAULT kind={expected} esr={esr:#x}");
    resume
}

fn reset() -> ! {
    unsafe {
        if ENTRY_EL.load(Ordering::Relaxed) == 2 {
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

#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    let _ = writeln!(Console, "MMU4K_FAIL {info}");
    reset()
}
