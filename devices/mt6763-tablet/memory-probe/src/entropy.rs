//! Diagnostic only: discard all sample bytes, publish counts, never seed crypto.
use super::{board, hardware::Heartbeat};
use core::arch::asm;
use gen_boot::fdt::Fdt;
use ogen_t40_port::entropy::{self, Health};

fn sample() -> [u32; 4] {
    let (a, b, c, d): (u64, u64, u64, u64);
    // Exact saved kernel: GET_RND=0xc2000238, x1="trng", x2..x7=0;
    // its SMCCC helper returns the four words in x0..x3. No guessed MMIO,
    // clocks or calls selected from a data file. All caller-saved regs clobbered.
    unsafe {
        asm!("smc #0",inout("x0")entropy::COMMAND=>a,inout("x1")entropy::MAGIC=>b,
        inout("x2")0u64=>c,inout("x3")0u64=>d,inout("x4")0u64=>_,inout("x5")0u64=>_,
        inout("x6")0u64=>_,inout("x7")0u64=>_,clobber_abi("C"),options(nostack));
    }
    [a as u32, b as u32, c as u32, d as u32]
}

pub fn run(tree: &Fdt<'_>, heartbeat: &mut Heartbeat) {
    board::trace(0x80, entropy::COMMAND, entropy::MAGIC);
    if let Err(error) = entropy::validate(tree) {
        board::trace(0x82, error as u64, 0);
        return;
    }
    let mut gate = Health::new();
    let mut error = 0;
    let start = super::counter();
    for _ in 0..entropy::STARTUP_BLOCKS {
        if super::counter().wrapping_sub(start) >= super::frequency() * 2 {
            error = entropy::Error::Timeout as u64;
            break;
        }
        heartbeat.poll();
        if let Err(failure) = gate.push(sample()) {
            error = failure as u64;
            break;
        }
    }
    let result = gate.report();
    board::trace(0x81, result.samples, result.ones);
    board::trace(0x82, error, u64::from(result.ready));
}
