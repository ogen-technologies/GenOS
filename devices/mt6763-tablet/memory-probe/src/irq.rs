//! Bounded native timer IRQ checkpoint. No device polling, logging, allocation
//! or watchdog service in IRQ context; forward progress stays in the main loop.
use super::{
    board,
    cpu_irq::{self, Cpu},
    hardware::Heartbeat,
};
use core::{
    arch::asm,
    ptr::{read_volatile, write_volatile},
};
use gen_boot::fdt::Fdt;
use ogen_t40_port::{
    boot::Resources,
    interrupts::{self, Error, Registers, TimerPpi},
};

struct Gic {
    distributor: usize,
    redistributor: usize,
}
impl Registers for Gic {
    fn distributor(&mut self, offset: u32) -> Result<u32, Error> {
        if !matches!(offset, 0 | 0xffe8) {
            return Err(Error::Transport);
        }
        Ok(unsafe { read_volatile((self.distributor + offset as usize) as *const u32) })
    }
    fn read(&mut self, offset: u32) -> Result<u32, Error> {
        if !matches!(
            offset,
            0 | 0xc | 0x14 | 0xffe8 | interrupts::CONFIG | interrupts::ENABLE | 0x10080
        ) {
            return Err(Error::Transport);
        }
        Ok(unsafe { read_volatile((self.redistributor + offset as usize) as *const u32) })
    }
    fn write(&mut self, offset: u32, value: u32) -> Result<(), Error> {
        if !matches!(
            offset,
            interrupts::DISABLE
                | interrupts::ENABLE
                | interrupts::CLEAR_PENDING
                | interrupts::CONFIG
        ) || (offset != interrupts::CONFIG && value != interrupts::TIMER_BIT)
        {
            return Err(Error::Transport);
        }
        unsafe {
            write_volatile((self.redistributor + offset as usize) as *mut u32, value);
            asm!("dsb sy", options(nostack));
        }
        Ok(())
    }
    fn priority(&mut self) -> Result<u8, Error> {
        Ok(unsafe {
            read_volatile((self.redistributor + interrupts::PRIORITY as usize) as *const u8)
        })
    }
    fn set_priority(&mut self, value: u8) -> Result<(), Error> {
        unsafe {
            write_volatile(
                (self.redistributor + interrupts::PRIORITY as usize) as *mut u8,
                value,
            );
            asm!("dsb sy", options(nostack));
        }
        Ok(())
    }
}

pub fn run(
    tree: &Fdt<'_>,
    resources: &Resources,
    entry_sre: u64,
    mpidr: u64,
    hz: u64,
    heartbeat: &mut Heartbeat,
) {
    board::trace(0x70, entry_sre, hz);
    if entry_sre & 9 != 9 || interrupts::timer_frequency(tree) != Ok(hz) {
        board::trace(0x7e, 1, 0);
        return;
    }
    let Some(cpu) = Cpu::prepare() else {
        board::trace(0x7e, 2, 0);
        return;
    };
    let mut registers = Gic {
        distributor: resources.gic_distributor.start as usize,
        redistributor: resources.gic_redistributors.start as usize,
    };
    let timer = match TimerPpi::prepare(&mut registers, mpidr) {
        Ok(v) => v,
        Err(error) => {
            board::trace(0x7e, 3, error as u64);
            cpu.restore();
            return;
        }
    };
    let (cpu_mask, cpu_mode) = Cpu::observation();
    board::trace(0x73, cpu_mask, cpu_mode);
    board::trace(
        0x74,
        u64::from(registers.read(interrupts::ENABLE).unwrap()),
        u64::from(registers.priority().unwrap()),
    );
    board::trace(
        0x75,
        u64::from(registers.read(interrupts::CONFIG).unwrap()),
        u64::from(registers.read(0x10080).unwrap()),
    );
    let measured = cpu_irq::measure(hz, || heartbeat.poll());
    let stopped = timer.stop(&mut registers).is_ok();
    cpu.restore();
    board::trace(0x71, measured.interrupts, measured.elapsed);
    board::trace(0x72, measured.unexpected, u64::from(stopped));
    board::trace(0x76, measured.timer_control, measured.pending_isr);
}
