//! Architectural GIC CPU interface and bounded IRQ measurement. The identical
//! implementation is exercised by irq-test on QEMU; no board MMIO lives here.
use core::{
    arch::asm,
    sync::atomic::{AtomicU64, Ordering},
};
static COUNT: AtomicU64 = AtomicU64::new(0);
static UNEXPECTED: AtomicU64 = AtomicU64::new(0);
static INTERVAL: AtomicU64 = AtomicU64::new(0);

pub struct Cpu {
    control: u64,
    priority: u64,
    binary: u64,
    group: u64,
}
impl Cpu {
    pub fn observation() -> (u64, u64) {
        let (control, priority, binary, group): (u64, u64, u64, u64);
        unsafe {
            asm!("mrs {a}, icc_ctlr_el1", "mrs {b}, icc_pmr_el1", "mrs {c}, icc_bpr1_el1", "mrs {d}, icc_igrpen1_el1",
            a=out(reg)control,b=out(reg)priority,c=out(reg)binary,d=out(reg)group,options(nomem,nostack));
        }
        ((priority << 32) | group, (control << 32) | binary)
    }
    /// The caller established EL2 SRE access and owns CPU0 with IRQ masked.
    pub fn prepare() -> Option<Self> {
        let mut sre: u64;
        unsafe {
            asm!("mrs {}, icc_sre_el1",out(reg)sre,options(nomem,nostack));
            asm!("msr icc_sre_el1, {}","isb",in(reg)sre|1,options(nostack));
            asm!("mrs {}, icc_sre_el1",out(reg)sre,options(nomem,nostack));
        }
        if sre & 1 == 0 {
            return None;
        }
        let (control, priority, binary, group);
        unsafe {
            asm!("mrs {a}, icc_ctlr_el1","mrs {b}, icc_pmr_el1","mrs {c}, icc_bpr1_el1","mrs {d}, icc_igrpen1_el1",a=out(reg)control,b=out(reg)priority,c=out(reg)binary,d=out(reg)group,options(nomem,nostack));
        }
        let result = Self {
            control,
            priority,
            binary,
            group,
        };
        unsafe {
            asm!("msr icc_ctlr_el1, {a}","msr icc_pmr_el1, {b}","msr icc_bpr1_el1, xzr","msr icc_igrpen1_el1, {c}","isb",a=in(reg)control&!2u64,b=in(reg)0x80u64,c=in(reg)group|1u64,options(nostack));
        }
        Some(result)
    }
    pub fn restore(self) {
        unsafe {
            asm!("msr icc_igrpen1_el1, {a}","msr icc_ctlr_el1, {b}","msr icc_pmr_el1, {c}","msr icc_bpr1_el1, {d}","isb",a=in(reg)self.group,b=in(reg)self.control,c=in(reg)self.priority,d=in(reg)self.binary,options(nostack));
        }
    }
}

pub struct Measurement {
    pub interrupts: u64,
    pub elapsed: u64,
    pub unexpected: u64,
    pub timer_control: u64,
    pub pending_isr: u64,
}
fn counter() -> u64 {
    let value;
    unsafe {
        asm!("mrs {}, cntpct_el0",out(reg)value,options(nomem,nostack));
    }
    value
}

/// Exactly one caller, valid architectural frequency, CPU0 IRQ vector installed
/// and timer PPI30 routed. Returns with physical timer disabled and IRQ masked.
pub fn measure(hz: u64, mut progress: impl FnMut()) -> Measurement {
    assert!((1_000_000..=1_000_000_000).contains(&hz));
    COUNT.store(0, Ordering::Relaxed);
    UNEXPECTED.store(0, Ordering::Relaxed);
    INTERVAL.store(hz / 100, Ordering::Relaxed);
    let start = counter();
    unsafe {
        asm!("msr cntp_tval_el0, {v}","msr cntp_ctl_el0, {one}","isb","msr daifclr, #2",v=in(reg)hz/100,one=in(reg)1u64,options(nostack));
    }
    while COUNT.load(Ordering::Relaxed) < 100
        && UNEXPECTED.load(Ordering::Relaxed) == 0
        && counter().wrapping_sub(start) < hz * 2
    {
        progress();
        core::hint::spin_loop();
    }
    let (timer_control, pending_isr);
    unsafe {
        asm!(
            "msr daifset, #2",
            "mrs {control}, cntp_ctl_el0",
            "mrs {pending}, isr_el1",
            "msr cntp_ctl_el0, xzr",
            "isb",
            control=out(reg)timer_control,pending=out(reg)pending_isr,
            options(nostack)
        );
    }
    Measurement {
        interrupts: COUNT.load(Ordering::Relaxed),
        elapsed: counter().wrapping_sub(start),
        unexpected: UNEXPECTED.load(Ordering::Relaxed),
        timer_control,
        pending_isr,
    }
}

#[unsafe(no_mangle)]
extern "C" fn probe_irq_handler() {
    let ack: u64;
    unsafe {
        asm!("mrs {}, icc_iar1_el1","dsb sy",out(reg)ack,options(nostack));
    }
    let id = ack & 0xffffff;
    if id == 30 {
        let interval = INTERVAL.load(Ordering::Relaxed);
        unsafe {
            asm!("msr cntp_tval_el0, {}","isb",in(reg)interval,options(nostack));
        }
        COUNT.fetch_add(1, Ordering::Relaxed);
    } else {
        UNEXPECTED.store(id + 1, Ordering::Relaxed);
        let mut saved: u64;
        // An unowned interrupt returns with IRQ masked instead of spinning.
        unsafe {
            asm!("msr cntp_ctl_el0, xzr","mrs {}, spsr_el1",out(reg)saved,options(nostack));
            saved |= 1 << 7;
            asm!("msr spsr_el1, {}",in(reg)saved,options(nostack));
        }
    }
    if id < 1020 {
        unsafe {
            asm!("dsb sy","msr icc_eoir1_el1, {}","isb",in(reg)ack,options(nostack));
        }
    }
}
