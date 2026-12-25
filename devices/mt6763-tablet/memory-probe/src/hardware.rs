//! Sole-CPU diagnostic MMIO boundary. Every address is validated against the
//! current FDT before access. GIC access is strictly read-only in this checkpoint.
use core::{
    arch::asm,
    ptr::{read_volatile, write_volatile},
};
use gen_boot::{Region, fdt::Fdt};
use ogen_t40_port::{
    boot::Resources,
    watchdog::{self, Registers, Watchdog},
};

struct Rgu {
    base: usize,
}
impl Registers for Rgu {
    fn read(&mut self, offset: u16) -> Result<u32, watchdog::Error> {
        if !matches!(offset, watchdog::MODE | watchdog::LENGTH | watchdog::STATUS) {
            return Err(watchdog::Error::Transport);
        }
        Ok(unsafe { read_volatile((self.base + usize::from(offset)) as *const u32) })
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), watchdog::Error> {
        if (offset, value) != (watchdog::RESTART, watchdog::RELOAD_KEY) {
            return Err(watchdog::Error::Transport);
        }
        unsafe {
            write_volatile((self.base + usize::from(offset)) as *mut u32, value);
            asm!("dsb sy", options(nostack));
        }
        Ok(())
    }
}

pub struct Heartbeat {
    registers: Rgu,
    watchdog: Watchdog,
}
impl Heartbeat {
    pub fn start(tree: &Fdt<'_>, hz: u64) -> Self {
        let area = watchdog::resource(tree).unwrap();
        let mut registers = Rgu {
            base: area.start as usize,
        };
        let watchdog = Watchdog::start(&mut registers, super::counter(), hz).unwrap();
        let initial = watchdog.snapshot();
        super::board::trace(0x60, u64::from(initial.mode), u64::from(initial.length));
        super::board::trace(0x61, u64::from(initial.status), watchdog.feed_count());
        Self {
            registers,
            watchdog,
        }
    }

    pub fn poll(&mut self) {
        self.watchdog
            .poll(&mut self.registers, super::counter())
            .unwrap();
    }

    pub fn completed(&self, elapsed: u64) {
        super::board::trace(0x66, self.watchdog.feed_count(), elapsed);
    }
}

pub fn regions(tree: &Fdt<'_>, resources: &Resources) -> [Region; 3] {
    [
        watchdog::resource(tree).unwrap(),
        resources.gic_distributor,
        // SGI/PPI frame is added only by the explicit timer checkpoint.
        Region::new(
            resources.gic_redistributors.start,
            if cfg!(feature = "timer-irq") {
                0x20000
            } else {
                0x10000
            },
        )
        .unwrap(),
    ]
}

pub fn inspect_gic(resources: &Resources) {
    let dist = resources.gic_distributor.start as usize;
    let redist = resources.gic_redistributors.start as usize;
    // Arm IHI0069: these registers have no read-clear side effects. Do not
    // infer secure ownership, enable IRQs or access ICC_* system registers.
    let read = |base: usize, offset| unsafe { read_volatile((base + offset) as *const u32) as u64 };
    super::board::trace(0x62, read(dist, 0), read(dist, 4));
    super::board::trace(0x63, read(dist, 8), read(dist, 0xffe8));
    let typer = unsafe { read_volatile((redist + 8) as *const u64) };
    super::board::trace(0x64, typer, read(redist, 0xffe8));
    super::board::trace(0x65, read(redist, 0), read(redist, 0x14));
}
