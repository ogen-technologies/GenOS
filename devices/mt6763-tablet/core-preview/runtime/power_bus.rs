//! Exact measurement-only WACS2 gateway. Retain the global lease across polls.
use ogen_t40_port::pwrap::{
    self, Error, Registers,
    analog::Channel,
    gauge::{CONTROL, OUTPUT},
};
const ENABLED: bool =
    super::power_read::ENABLED || super::charge_trial::ENABLED || super::system_charge::ENABLED;
#[derive(Clone, Copy)]
pub(super) enum Role {
    Gauge,
    Adc(Channel),
}
pub(super) struct Bus {
    role: Role,
    argument: u32,
    preimage: Option<u16>,
    step: u8,
}
impl Bus {
    pub(super) const fn new(role: Role) -> Self {
        Self {
            role,
            argument: 0,
            preimage: None,
            step: 0,
        }
    }
}
impl Registers for Bus {
    fn read(&mut self, offset: u16) -> Result<u32, Error> {
        if !ENABLED || offset != pwrap::STATUS {
            return Err(Error::Transport);
        }
        // SAFETY: the validated BSP maps WACS2, and this cold owner retains
        // the exclusive PMIC lease until success or quarantine.
        let value = unsafe { crate::arch::aarch64::mmio::read32(0x1000d000 + usize::from(offset)) };
        let address = match self.role {
            Role::Gauge => u32::from(CONTROL),
            Role::Adc(_) => 0x7ec,
        };
        if self.argument == (address >> 1) << 16 && value >> 16 & 7 == 6 {
            self.preimage = Some(value as u16);
        }
        Ok(value)
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error> {
        let read = offset == pwrap::COMMAND
            && match self.role {
                Role::Gauge => [8u32, u32::from(CONTROL), u32::from(OUTPUT)]
                    .iter()
                    .any(|a| value == (*a >> 1) << 16),
                Role::Adc(channel) => [8u32, 0x7ec, u32::from(channel.result_address())]
                    .iter()
                    .any(|a| value == (*a >> 1) << 16),
            };
        let write = offset == pwrap::COMMAND
            && self.preimage.is_some_and(|before| match self.role {
                Role::Gauge => [1u16, 8, 0]
                    .get(usize::from(self.step))
                    .is_some_and(|&command| {
                        value
                            == 1 << 31
                                | ((u32::from(CONTROL) >> 1) << 16)
                                | u32::from((before & !15) | command)
                    }),
                Role::Adc(channel) => {
                    self.step == 0
                        && value
                            == 1 << 31
                                | ((0x7ec >> 1) << 16)
                                | u32::from(before | channel.request_bit())
                }
            });
        if !ENABLED || !(read || write || offset == pwrap::CLEAR_VALID && value == 1) {
            return Err(Error::Transport);
        }
        if write {
            self.step += 1;
        }
        if offset == pwrap::COMMAND {
            self.argument = value;
        }
        // SAFETY: only fixed measurement reads, latch commands and ADC request
        // bits above reach the mapped WACS2 command/ack registers.
        unsafe {
            crate::arch::aarch64::mmio::write32(0x1000d000 + usize::from(offset), value);
        }
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
}
