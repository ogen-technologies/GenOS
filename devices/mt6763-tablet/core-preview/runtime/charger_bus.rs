//! Exclusive cold charger controller lease. Clock/pin state is never changed.
//! Read-only diagnostics retain their selector-only access. Charge-trial uses
//! an exact transaction sequence selected by the typed ETA policy owner.
use ogen_t40_port::i2c::{self, Inherited, Registers};
const ENABLED: bool = super::usb_diag::CHARGER || super::system_charge::ENABLED;
const I2C: usize = 0x11014000;
const SAVED: [u16; 12] = [
    4, 8, 0x10, 0x14, 0x18, 0x1c, 0x20, 0x28, 0x2c, 0x48, 0x6c, 0x70,
];

pub(super) enum Access {
    Init,
    Read,
    Restore,
    Policy(ogen_t40_port::eta6963::Operation, u8),
}
pub(super) struct Bus {
    pub(super) mode: Access,
    saved: [u16; 12],
    setup: u8,
}
impl Bus {
    pub(super) fn arm(
        &mut self,
        operation: ogen_t40_port::eta6963::Operation,
    ) -> Result<(), i2c::Error> {
        if !super::charge_trial::ENABLED && !super::system_charge::ENABLED {
            return Err(i2c::Error::Invalid);
        }
        self.mode = Access::Policy(operation, 0);
        Ok(())
    }

    pub(super) fn capture() -> Result<Self, i2c::Error> {
        let mut value = Self {
            mode: Access::Init,
            saved: [0; 12],
            setup: 0,
        };
        for (index, offset) in SAVED.into_iter().enumerate() {
            value.saved[index] = value.read(offset)?;
        }
        let state = Inherited {
            start: value.read(i2c::START)?,
            irq_mask: value.saved[1],
            control: value.saved[2],
            reset: value.read(0x50)?,
        };
        let daif: u64;
        // SAFETY: read the actual exception mask; never change it to admit a
        // live bus. This branch runs before kernel timer/GIC initialization.
        unsafe {
            core::arch::asm!("mrs {}, daif",out(reg)daif,options(nomem,nostack));
        }
        super::trace::record(0x396, u64::from(state.start), u64::from(state.irq_mask));
        super::trace::record(
            0x397,
            u64::from(state.control),
            u64::from(value.read(i2c::STATUS)?),
        );
        super::trace::record(0x398, u64::from(value.saved[6]), u64::from(value.saved[11]));
        super::trace::record(0x399, u64::from(value.saved[3]), u64::from(value.saved[4]));
        super::trace::record(0x39a, daif, u64::from(state.reset));
        if !state.adoptable(daif) {
            return Err(i2c::Error::Busy);
        }
        Ok(value)
    }
    pub(super) fn restore(&mut self) -> Result<(), i2c::Error> {
        if self.read(i2c::START)? & 1 != 0 || self.read(0x50)? & 1 != 0 {
            return Err(i2c::Error::Busy);
        }
        self.mode = Access::Restore;
        // No START/FIFO/reset replay. Restore only the captured idle config.
        for (index, offset) in SAVED.into_iter().enumerate() {
            if offset == 8 {
                continue;
            }
            self.write(offset, self.saved[index])?;
            if self.read(offset)? != self.saved[index] {
                return Err(i2c::Error::Transport);
            }
        }
        // Basic firmware IRQ enables are restored only after all other
        // preimages. CPU IRQ/FIQ stay masked until the diagnostic reboots.
        self.write(8, self.saved[1])?;
        if self.read(8)? != self.saved[1] {
            return Err(i2c::Error::Transport);
        }
        Ok(())
    }
}
impl Registers for Bus {
    fn read(&mut self, offset: u16) -> Result<u16, i2c::Error> {
        if !ENABLED || !(SAVED.contains(&offset) || matches!(offset, 0 | 0x0c | 0x24 | 0x30 | 0x50))
        {
            return Err(i2c::Error::Transport);
        }
        Ok(unsafe { core::ptr::read_volatile((I2C + usize::from(offset)) as *const u16) })
    }
    fn write(&mut self, offset: u16, value: u16) -> Result<(), i2c::Error> {
        let allowed = match &mut self.mode {
            Access::Policy(op, step) => {
                let sequence = match *op {
                    ogen_t40_port::eta6963::Operation::Read(reg) if reg <= 11 => [
                        (8, 0),
                        (0xc, 0x1ff),
                        (0x38, 1),
                        (0x10, 0x3a),
                        (4, 0xd6),
                        (0x14, 1),
                        (0x6c, 1),
                        (0x18, 2),
                        (0, u16::from(reg)),
                        (0x24, 1),
                        (0xc, 0x1ff),
                        (0xffff, 0),
                    ],
                    ogen_t40_port::eta6963::Operation::Write(change) => [
                        (8, 0),
                        (0xc, 0x1ff),
                        (0x38, 1),
                        (0x10, 0x28),
                        (0x1c, 2),
                        (4, 0xd6),
                        (0x14, 2),
                        (0x6c, 0),
                        (0x18, 1),
                        (0, u16::from(change.register())),
                        (0, u16::from(change.value())),
                        (0x24, 1),
                    ],
                    _ => return Err(i2c::Error::Invalid),
                };
                let expected = if *step == 12 {
                    Some((0xc, 0x1ff))
                } else {
                    sequence.get(usize::from(*step)).copied()
                };
                if expected == Some((offset, value)) {
                    *step += 1;
                    true
                } else {
                    false
                }
            }
            Access::Restore => SAVED
                .iter()
                .position(|&r| r == offset)
                .is_some_and(|i| self.saved[i] == value),
            Access::Init => matches!(
                (offset, value),
                (0x50, 1)
                    | (8, 0)
                    | (0x40, 3)
                    | (0x70, 0x404)
                    | (0x20, 0x31f)
                    | (0x2c, 0xdf)
                    | (0x48, 0)
                    | (0x28, 0x8001)
                    | (0x10, 0x28)
                    | (0x0c, 0x1ff)
            ),
            Access::Read => {
                let bit = match (offset, value) {
                    (0x10, 0x3a) => 1,
                    (4, 0xd6) => 2,
                    (0x14, 1) => 4,
                    (0x6c, 1) => 8,
                    (0x18, 2) => 16,
                    (0, 0 | 1 | 4 | 5 | 8 | 11) => 32,
                    _ => 0,
                };
                self.setup |= bit;
                matches!((offset, value), (8, 0) | (0x0c, 0x1ff) | (0x38, 1))
                    || bit != 0
                    || offset == 0x24 && value == 1 && self.setup == 63
            }
        };
        if !ENABLED || !allowed {
            return Err(i2c::Error::Transport);
        }
        if offset == 0x24 {
            self.setup = 0;
        }
        unsafe { core::ptr::write_volatile((I2C + usize::from(offset)) as *mut u16, value) };
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
}
