//! Exact T40 MUSB handoff for the isolated lab image. EP0 PIO only.
//! PHY recovery follows the saved LK, never guesses another board's setup.
pub use ogen_lab_protocol;
use ogen_lab_protocol::{Action, Device, PACKET, Setup};

pub const MAC: usize = 0x1120_0000;
pub const PHY: usize = 0x11f4_0000;
pub const PHY_REGS: [u16; 5] = [0x818, 0x81c, 0x820, 0x868, 0x86c];
pub const QMU_GLOBAL: u16 = 0xb00;
const QMU_EP1_ENABLES: u32 = 0x0001_0001;
// Observed on this exact T40 in session 7824d87d. Not an endpoint enable:
// the original LK/kernel update only the selected endpoint bits with RMW.
// Its unspecified meaning is deliberately NOT used as an access permission.
const QMU_INHERITED_FIELD: u32 = 0x8000;

/// Clear only the two queues owned by the inspected LK. Preserve the observed
/// non-queue field; every other bit still rejects this board-specific handoff.
pub fn disabled_qmu_global(value: u32) -> Result<u32, Error> {
    if value & !(QMU_EP1_ENABLES | QMU_INHERITED_FIELD) != 0 {
        return Err(Error::Handoff);
    }
    Ok(value & !QMU_EP1_ENABLES)
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Transport,
    Handoff,
    Busy,
    Packet,
}
/// Boot-only progress, including the last public controller value inspected.
/// An observer must not run from `poll`: packet handling keeps its fixed budget.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Milestone {
    Identity = 0x10,
    Detach,
    Dma,
    Queues,
    Phy,
    Endpoints,
    Connected,
}
pub trait Registers {
    fn read8(&mut self, offset: u16) -> Result<u8, Error>;
    fn write8(&mut self, offset: u16, value: u8) -> Result<(), Error>;
    fn read16(&mut self, offset: u16) -> Result<u16, Error>;
    fn write16(&mut self, offset: u16, value: u16) -> Result<(), Error>;
    fn read32(&mut self, offset: u16) -> Result<u32, Error>;
    fn write32(&mut self, offset: u16, value: u32) -> Result<(), Error>;
    fn phy(&mut self, offset: u16) -> Result<u32, Error>;
    fn set_phy(&mut self, offset: u16, value: u32) -> Result<(), Error>;
    fn delay_us(&mut self, micros: u32);
    fn checkpoint(&mut self, _stage: Milestone, _register: u16, _value: u32) {}
}
fn change(bus: &mut impl Registers, offset: u16, clear: u32, set: u32) -> Result<(), Error> {
    let old = bus.phy(offset)?;
    if old == u32::MAX {
        return Err(Error::Transport);
    }
    bus.set_phy(offset, (old & !clear) | set)
}
/// Same two small PHY routines as LK 0x5600d2ec and 0x5600d414.
/// The original clock/rail must still be enabled. No PMIC, PLL or DVFS changes.
pub fn recover_phy(bus: &mut impl Registers) -> Result<(), Error> {
    for (r, c, s) in [
        (0x868, 0x04000000, 0),
        (0x86c, 0x10000, 0),
        (0x820, 0x300, 0),
        (0x818, 0x800000, 0),
        (0x820, 0, 0x40000),
        (0x820, 0x30000, 0),
        (0x818, 0, 0x100000),
        (0x868, 0x40000, 0),
        (0x818, 0xff000000, 0),
        (0x818, 0, 0x40000000),
    ] {
        change(bus, r, c, s)?;
    }
    bus.delay_us(800);
    for (r, c, s) in [
        (0x81c, 0x1000, 0),
        (0x868, 0x04000000, 0),
        (0x86c, 0x10000, 0),
        (0x820, 0x200, 0),
        (0x820, 0x100, 0),
        (0x868, 0x40000, 0),
        (0x868, 0xc0, 0),
        (0x868, 0x30, 0),
        (0x868, 4, 0),
        (0x868, 0x3c00, 0),
        (0x868, 0xba0000, 0),
        (0x818, 0x800000, 0),
        (0x818, 0, 0x100000),
        (0x818, 0xff000000, 0),
        (0x818, 0, 0x40000000),
    ] {
        change(bus, r, c, s)?;
    }
    bus.delay_us(800);
    change(bus, 0x86c, 0x10, 0)?;
    change(bus, 0x86c, 0, 0x2f)?;
    change(bus, 0x86c, 0, 0x3f00)
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Stage {
    Setup,
    ArmingIn(u8),
    Sending,
    StatusIn,
    StatusOut,
}
pub struct Control<'a> {
    device: Device<'a>,
    stage: Stage,
    pub resets: u32,
    pub setups: u32,
    pub packets: u32,
}
impl<'a> Control<'a> {
    pub fn start(
        bus: &mut impl Registers,
        report: &'a [u8],
        session: [u8; 16],
    ) -> Result<Self, Error> {
        let device = Device::new(report, session).ok_or(Error::Handoff)?;
        bus.checkpoint(Milestone::Identity, 0x6c, 0);
        let version = bus.read16(0x6c)?;
        bus.checkpoint(Milestone::Identity, 0x6c, u32::from(version));
        if matches!(version, 0 | 0xffff) {
            return Err(Error::Handoff);
        }
        let device_control = bus.read8(0x60)?;
        bus.checkpoint(Milestone::Identity, 0x60, u32::from(device_control));
        if device_control & 4 != 0 {
            return Err(Error::Handoff);
        }
        // Remove pull-up before touching any inherited queue. No new DMA starts.
        let power = bus.read8(1)?;
        bus.checkpoint(Milestone::Detach, 1, u32::from(power));
        bus.write8(1, power & !0x40)?;
        // Saved LK has only EP1 QMU RX/TX. Unknown ownership is a hard refusal.
        let queues = bus.read32(QMU_GLOBAL)?;
        bus.checkpoint(Milestone::Queues, QMU_GLOBAL, queues);
        let disabled = disabled_qmu_global(queues)?;
        for i in 0..8 {
            let register = 0x204 + i * 16;
            let dma = bus.read16(register)?;
            bus.checkpoint(Milestone::Dma, register, u32::from(dma));
            if dma & 1 != 0 {
                return Err(Error::Busy);
            }
        }
        for register in [0x810, 0xa00] {
            let queue = bus.read32(register)?;
            bus.checkpoint(Milestone::Queues, register, queue);
            if queue & 0x8000 != 0 {
                bus.write32(register, 4)?;
                let mut stopped = false;
                for _ in 0..1000 {
                    if bus.read32(register)? & 0x8000 == 0 {
                        stopped = true;
                        break;
                    }
                    bus.delay_us(1);
                }
                if !stopped {
                    return Err(Error::Busy);
                }
            }
        }
        if queues != disabled {
            bus.write32(QMU_GLOBAL, disabled)?;
        }
        let observed = bus.read32(QMU_GLOBAL)?;
        bus.checkpoint(Milestone::Queues, QMU_GLOBAL, observed);
        if observed != disabled {
            return Err(Error::Busy);
        }
        bus.write16(6, 0)?;
        bus.write16(8, 0)?;
        bus.write8(0xb, 0)?;
        bus.write32(0xa4, 0)?; // L1 interrupt mask; no GIC route is acquired.
        bus.checkpoint(Milestone::Phy, 0, 0);
        recover_phy(bus)?;
        bus.checkpoint(Milestone::Endpoints, 0, 0);
        bus.write8(0xe, 0)?;
        bus.write8(0, 0)?;
        bus.write16(0x12, 0x100)?;
        let status = bus.read8(0xa)?;
        bus.write8(0xa, status)?; // This MediaTek implementation is W1C.
        bus.delay_us(20_000);
        // Full speed is sufficient for ~10 KiB. HS and remote wake stay off.
        bus.write8(1, 0x40)?;
        bus.checkpoint(Milestone::Connected, 1, 0x40);
        Ok(Self {
            device,
            stage: Stage::Setup,
            resets: 0,
            setups: 0,
            packets: 0,
        })
    }
    fn packet(&mut self, bus: &mut impl Registers) -> Result<(), Error> {
        let mut bytes = [0; PACKET];
        let (count, last) = self.device.packet(&mut bytes).ok_or(Error::Packet)?;
        for byte in &bytes[..count] {
            bus.write8(0x20, *byte)?;
        }
        bus.write16(0x12, 2 | if last { 8 } else { 0 })?;
        self.stage = if last {
            Stage::StatusOut
        } else {
            Stage::Sending
        };
        self.packets = self.packets.saturating_add(1);
        Ok(())
    }
    /// One control packet, <=64 bytes and a fixed number of MMIO operations.
    pub fn poll(&mut self, bus: &mut impl Registers) -> Result<(), Error> {
        let status = bus.read8(0xa)?;
        if status != 0 {
            bus.write8(0xa, status)?;
        }
        if status & 4 != 0 {
            self.device.reset();
            self.stage = Stage::Setup;
            bus.write8(0, 0)?;
            self.resets = self.resets.saturating_add(1);
        }
        bus.write8(0xe, 0)?;
        let mut csr = bus.read16(0x12)?;
        if csr & 0x10 != 0 {
            bus.write16(0x12, 0x80)?;
            self.device.abort();
            self.stage = Stage::Setup;
            csr = bus.read16(0x12)?;
        }
        if csr & 4 != 0 {
            bus.write16(0x12, 0)?;
            self.device.abort();
            self.stage = Stage::Setup;
            return Ok(());
        }
        // EP0 shares its RX/TX FIFO. The exact stock kernel releases SETUP
        // with CSR0=0x40 and observes RXPKTRDY clear before writing a reply
        // (0x50812c..0x508150). Combining release and TX after filling the
        // still-owned FIFO can corrupt the first descriptor. One sample per
        // poll, no spin/delay/observer; 32 unsuccessful samples refuse the run.
        if let Stage::ArmingIn(remaining) = self.stage {
            if csr & 1 != 0 {
                if remaining <= 1 {
                    return Err(Error::Busy);
                }
                self.stage = Stage::ArmingIn(remaining - 1);
            } else {
                self.packet(bus)?;
            }
            return Ok(());
        }
        // DATAEND is retired after the status packet was acknowledged, not
        // when it was merely queued. A reset/SETUPEND above cancels this commit.
        if self.stage == Stage::StatusIn && csr & (8 | 2) == 0 {
            self.device.status_complete();
            bus.write8(0, self.device.address())?;
            self.stage = Stage::Setup;
        }
        if csr & 1 != 0 {
            let count = bus.read16(0x18)?;
            if count == 0 && self.stage == Stage::StatusOut {
                bus.write16(0x12, 0x40)?;
                self.stage = Stage::Setup;
                return Ok(());
            }
            if count != 8 {
                self.device.abort();
                self.stage = Stage::Setup;
                bus.write16(0x12, 0x60)?;
                return Ok(());
            }
            let mut setup = [0; 8];
            for b in &mut setup {
                *b = bus.read8(0x20)?;
            }
            self.setups = self.setups.saturating_add(1);
            match self.device.setup(Setup::from(setup)) {
                Action::Data => {
                    bus.write16(0x12, 0x40)?;
                    self.stage = Stage::ArmingIn(32);
                }
                Action::Status => {
                    bus.write16(0x12, 0x48)?;
                    self.stage = Stage::StatusIn;
                }
                Action::Stall => {
                    bus.write16(0x12, 0x60)?;
                    self.stage = Stage::Setup;
                }
            }
        } else if self.stage == Stage::Sending && csr & 2 == 0 {
            self.packet(bus)?;
        }
        Ok(())
    }
    pub fn disconnect(bus: &mut impl Registers) -> Result<(), Error> {
        let power = bus.read8(1)?;
        bus.write8(1, power & !0x40)
    }
}
