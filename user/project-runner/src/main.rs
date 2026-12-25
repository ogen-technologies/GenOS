//! GAPP3 runner marker, built for each real ISA. The admitted ABI6 host executes
//! the signed typed Program under the application's identity. A generic EL0 host
//! must never reinterpret its document or silently fall back to another app.
#![no_std]
#![no_main]

#[used]
#[unsafe(link_section = ".rodata.project")]
static HOST_PROJECT_V1: [u8; 24] = *b"OGEN-HOST-PROJECT\0\x01\0\0\0\0\0";

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
extern "C" fn _start() -> ! {
    gen_app_sdk::exit(gen_abi::syscall::ENOSYS)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    gen_app_sdk::exit(gen_abi::syscall::ENOSYS)
}
