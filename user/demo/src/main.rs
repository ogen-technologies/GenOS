#![no_std]
#![no_main]
use core::{arch::asm, panic::PanicInfo};
use gen_abi::{STACK_BASE, syscall::*};
#[cfg(target_arch = "x86_64")]
mod inference_probe;
mod segmented;
mod telephony;

// A separate physical copy exists in each application's image.
static mut PRIVATE: u64 = 0;

fn call(number: u64, a: u64, b: u64, c: u64) -> i64 {
    let result: u64;
    // SAFETY: the kernel preserves all registers except x0. Pointer arguments
    // are checked by the kernel; this wrapper does not dereference them.
    unsafe {
        #[cfg(target_arch = "aarch64")]
        asm!("svc #0", in("x8") number, inlateout("x0") a => result,
        in("x1") b, in("x2") c, options(nostack));
        #[cfg(target_arch = "x86_64")]
        asm!("int 0x80",in("r8")number,inlateout("rax")a=>result,in("rdi")b,in("rsi")c,options(nostack));
    }
    result as i64
}
fn exit(value: i64) -> ! {
    call(EXIT, value as u64, 0, 0);
    loop {
        core::hint::spin_loop();
    }
}

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
extern "C" fn _start(mode: u64, argument: u64) -> ! {
    let result = match mode {
        0 => match argument {
            0 => call(UPTIME, 0, 0, 0),
            1 => call(RESOURCE, 3, 0, 0), // Rear camera: never fabricate sensor data.
            _ => {
                let text = b"Bonjour depuis une application Rust EL0";
                call(NOTE_WRITE, text.as_ptr() as u64, text.len() as u64, 0)
            }
        },
        // Deliberately hostile probes, reachable only from the trusted test runner.
        1 => unsafe {
            #[cfg(target_arch = "aarch64")]
            asm!("ldr xzr, [{p}]", p = in(reg) 0x40200000u64, options(nostack));
            #[cfg(target_arch = "x86_64")]
            asm!("mov rax, [{p}]",p=in(reg)0x02000000u64,out("rax")_,options(nostack));
            101
        },
        2 => unsafe {
            #[cfg(target_arch = "aarch64")]
            asm!("str xzr, [{p}]", p = in(reg) 0x40200000u64, options(nostack));
            #[cfg(target_arch = "x86_64")]
            asm!("mov qword ptr [{p}], 0",p=in(reg)0x02000000u64,options(nostack));
            102
        },
        3 => unsafe {
            #[cfg(target_arch = "aarch64")]
            asm!("str xzr, [{p}]", p = in(reg) 0x09000000u64, options(nostack));
            #[cfg(target_arch = "x86_64")]
            asm!("mov qword ptr [{p}], 0",p=in(reg)0xfee00000u64,options(nostack));
            103
        },
        4 => unsafe {
            #[cfg(target_arch = "aarch64")]
            asm!("blr {p}", p = in(reg) STACK_BASE, clobber_abi("C"));
            #[cfg(target_arch = "x86_64")]
            asm!("call {p}",p=in(reg)STACK_BASE,clobber_abi("C"));
            104
        },
        5 => unsafe {
            #[cfg(target_arch = "aarch64")]
            asm!("ldr xzr, [{p}]", p = in(reg) STACK_BASE - 8, options(nostack));
            #[cfg(target_arch = "x86_64")]
            asm!("mov rax, [{p}]",p=in(reg)STACK_BASE-8,out("rax")_,options(nostack));
            105
        },
        6 => {
            if call(999, 0, 0, 0) != ENOSYS {
                exit(106);
            }
            for pointer in [0x40200000, u64::MAX - 3, (STACK_BASE - 8) as u64] {
                if call(NOTE_WRITE, pointer, 16, 0) != EFAULT {
                    exit(107);
                }
            }
            let text = b"read-only buffer";
            if call(NOTE_READ, text.as_ptr() as u64, text.len() as u64, 0) != EFAULT {
                exit(108);
            }
            0
        }
        7 => loop {
            core::hint::spin_loop();
        },
        8 => {
            unsafe {
                core::ptr::write_volatile(&raw mut PRIVATE, argument);
            }
            0
        }
        9 => unsafe { core::ptr::read_volatile(&raw const PRIVATE) as i64 },
        10 => unsafe {
            #[cfg(target_arch = "aarch64")]
            asm!("ldr xzr, [{p}]", p = in(reg) argument, options(nostack));
            #[cfg(target_arch = "x86_64")]
            asm!("mov rax, [{p}]",p=in(reg)argument,out("rax")_,options(nostack));
            110
        },
        11 => {
            let text = b"isolated app note";
            // x2 cannot impersonate another app: the kernel ignores it.
            call(
                NOTE_WRITE,
                text.as_ptr() as u64,
                text.len() as u64,
                argument,
            )
        }
        12 => call(SHARE_NOTE, argument, 0, 0),
        13 => {
            let mut bytes = [0u8; 128];
            call(INBOX_READ, bytes.as_mut_ptr() as u64, 128, 0)
        }
        14 => {
            let bytes = b"GDS1\x03\x00\x00\x00\x3c\x00\x00\x00shared by EL0";
            call(
                WIDGET_PUBLISH,
                bytes.as_ptr() as u64,
                bytes.len() as u64,
                argument,
            )
        }
        15 => call(WIDGET_PUBLISH, 0x4020_0000, 20, 0),
        16 => {
            let bytes = b"BAD1\x03\x00\x00\x00\x3c\x00\x00\x00invalid";
            call(WIDGET_PUBLISH, bytes.as_ptr() as u64, bytes.len() as u64, 0)
        }
        17 => segmented::run(argument),
        #[cfg(target_arch = "x86_64")]
        18 => inference_probe::unowned_syscall(),
        100..=118 => telephony::run(mode, argument),
        _ => EINVAL,
    };
    exit(result)
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    exit(-255)
}
