//! QEMU-only software SPI injection through the board lease's exact Rust code.
//! Tests GIC delivery and restore, not a Mali interrupt line or secure firmware.
use core::{
    arch::asm,
    fmt::Write,
    sync::atomic::{AtomicU32, Ordering},
};
use ogen_t40_port::interrupts::spi::{Error, Lease, LevelSource, Registers, Security};
const D: usize = 0x08000000;
// QEMU virt exposes fewer SPIs than this tablet. Exercise the same lease on
// implemented INTID 200; host protocol tests also cover the tablet's INTID 290.
const ID: u32 = 200;
const WORD: u32 = ID / 32 * 4;
const BIT: u32 = 1 << (ID % 32);
static COUNT: AtomicU32 = AtomicU32::new(0);
static BAD: AtomicU32 = AtomicU32::new(0);
static MAILBOX: ogen_t40_port::gpu::job_event::Mailbox =
    ogen_t40_port::gpu::job_event::Mailbox::new();
struct Bus;
struct SyntheticSource;
impl LevelSource for SyntheticSource {
    fn quiesce(&mut self) -> Result<(), Error> {
        // No physical line in this harness; only software-set pending state.
        Ok(())
    }
}
impl Registers for Bus {
    fn read32(&mut self, o: u32) -> Result<u32, Error> {
        Ok(super::read(D + o as usize))
    }
    fn write32(&mut self, o: u32, v: u32) -> Result<(), Error> {
        assert!(
            o == 0xc00 + ID / 16 * 4
                || ([0x100 + WORD, 0x180 + WORD, 0x280 + WORD].contains(&o) && v == BIT)
        );
        super::write(D + o as usize, v);
        Ok(())
    }
    fn priority(&mut self, id: u32) -> Result<u8, Error> {
        assert_eq!(id, ID);
        Ok(unsafe { core::ptr::read_volatile((D + 0x400 + ID as usize) as *const u8) })
    }
    fn set_priority(&mut self, id: u32, v: u8) -> Result<(), Error> {
        assert_eq!(id, ID);
        unsafe {
            core::ptr::write_volatile((D + 0x400 + ID as usize) as *mut u8, v);
            asm!("dsb sy", options(nostack));
        }
        Ok(())
    }
    fn route(&mut self, id: u32) -> Result<u64, Error> {
        assert_eq!(id, ID);
        Ok(unsafe { core::ptr::read_volatile((D + 0x6000 + ID as usize * 8) as *const u64) })
    }
    fn set_route(&mut self, id: u32, v: u64) -> Result<(), Error> {
        assert_eq!(id, ID);
        unsafe {
            core::ptr::write_volatile((D + 0x6000 + ID as usize * 8) as *mut u64, v);
            asm!("dsb sy", options(nostack));
        }
        Ok(())
    }
}
#[unsafe(no_mangle)]
extern "C" fn probe_irq_handler() {
    let ack: u64;
    unsafe {
        asm!("mrs {}, icc_iar1_el1","dsb sy",out(reg)ack,options(nostack));
    }
    if ack & 0xffffff == u64::from(ID) {
        if COUNT.load(Ordering::Relaxed) < 6 {
            MAILBOX.interrupt(1);
        }
        COUNT.fetch_add(1, Ordering::Release);
    } else {
        BAD.store((ack as u32) + 1, Ordering::Release);
    }
    if ack & 0xffffff < 1020 {
        unsafe {
            asm!("dsb sy","msr icc_eoir1_el1, {}","isb",in(reg)ack,options(nostack));
        }
    }
}
pub fn run(entry: u64) -> ! {
    // This harness owns the synthetic single-world GIC; the lease itself may
    // never set IGROUPR. Real hardware retains its firmware's group assignment.
    super::write(D + 0x80 + WORD as usize, BIT);
    assert_eq!(
        Lease::new(ID, Security::TwoWorlds)
            .unwrap()
            .prepare(&mut Bus),
        Err(Error::Security)
    );
    let mut lease = Lease::new(ID, Security::SingleWorld).unwrap();
    let initial = lease.snapshot(&mut Bus).unwrap();
    let _ = writeln!(super::Console, "GPU_SPI_INITIAL {initial:?}");
    // Exercise stale-pending removal before enabling delivery, too. Nothing
    // may reach the CPU until the first explicit event in the loop below.
    super::write(D + 0x200 + WORD as usize, BIT);
    lease.prepare_level(&mut Bus, &mut SyntheticSource).unwrap();
    let ctl: u64;
    unsafe {
        asm!("mrs {}, icc_sre_el1",out(reg)ctl,options(nomem,nostack));
        asm!("msr icc_sre_el1, {}","isb",in(reg)ctl|1,options(nostack));
        asm!("msr cntp_ctl_el0, xzr","msr icc_ctlr_el1, xzr","msr icc_bpr1_el1, xzr",
            "msr icc_pmr_el1, {priority}","msr icc_igrpen1_el1, {one}","isb","msr daifclr, #2",
            priority=in(reg)0x80u64,one=in(reg)1u64,options(nostack));
    }
    for n in 1..=100 {
        if n <= 6 {
            unsafe {
                asm!("msr daifset, #2", options(nostack));
            }
            assert_eq!(MAILBOX.arm(), Ok(n));
            assert_eq!(MAILBOX.ready(n), Ok(false));
            unsafe {
                asm!("msr daifclr, #2", options(nostack));
            }
        }
        super::write(D + 0x200 + WORD as usize, BIT);
        for _ in 0..100_000 {
            if COUNT.load(Ordering::Acquire) >= n {
                break;
            }
            core::hint::spin_loop();
        }
        assert_eq!(COUNT.load(Ordering::Acquire), n);
        assert_eq!(BAD.load(Ordering::Acquire), 0);
        if n <= 6 {
            unsafe {
                asm!("msr daifset, #2", options(nostack));
            }
            assert_eq!(MAILBOX.ready(n), Ok(true));
            MAILBOX.retire(n).unwrap();
            unsafe {
                asm!("msr daifclr, #2", options(nostack));
            }
        }
    }
    unsafe {
        asm!("msr daifset, #2", options(nostack));
    }
    lease.begin_stop(&mut Bus).unwrap();
    assert!((0..100_000).any(|_| lease.poll_stop(&mut Bus).unwrap()));
    assert_eq!(lease.snapshot(&mut Bus).unwrap(), initial);
    assert_eq!(MAILBOX.received(), 6);
    assert!(!MAILBOX.failed());
    let _ = writeln!(
        super::Console,
        "GPU_JOB_EVENT_PASS entry_el={entry} tickets=6"
    );
    let _ = writeln!(
        super::Console,
        "GPU_SPI_PASS entry_el={entry} count=100 restored=1 unexpected=0"
    );
    super::poweroff()
}
