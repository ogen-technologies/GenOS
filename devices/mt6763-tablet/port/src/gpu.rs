//! First GPU checkpoint: inherited, always-on dependencies only.
//!
//! This protocol cannot write a clock, rail or power domain, and deliberately
//! has no GPU/MFG register address. A powered status bit is not an access lease.
use crate::pwrap::{self, Counter, Field, Reader};
pub mod arena;
pub mod batch;
pub mod bifrost;
pub mod cache;
pub mod clear_image;
pub mod control;
pub mod dma;
pub mod dma_image;
pub mod effects_image;
pub mod fault;
pub mod fault_case;
pub mod frame;
pub use crate::interrupts::spi as irq;
pub mod job;
pub mod job_event;
pub mod live;
pub mod materials_image;
pub mod memory;
pub use crate::interrupts::polarity;
pub mod power;
pub mod programs;
pub mod raster_image;
pub mod sampled_image;
pub mod scanout;
pub mod scanout_image;
pub mod scene;
pub mod shader;
pub mod shader_code;
pub mod shader_image;
pub mod stream_image;
pub mod vertex_image;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Register {
    PowerStatus,
    PowerStatusSecond,
    AsyncControl,
    MfgControl,
    Core0Control,
    Core1Control,
    BusProtection,
    BusProtectionSecond,
    WayControl,
    ClockMux,
    PllControl,
    PllFrequency,
    PllPower,
}
impl Register {
    pub const ALL: [Self; 13] = [
        Self::PowerStatus,
        Self::PowerStatusSecond,
        Self::AsyncControl,
        Self::MfgControl,
        Self::Core0Control,
        Self::Core1Control,
        Self::BusProtection,
        Self::BusProtectionSecond,
        Self::WayControl,
        Self::ClockMux,
        Self::PllControl,
        Self::PllFrequency,
        Self::PllPower,
    ];
    pub const fn address(self) -> usize {
        match self {
            Self::PowerStatus => 0x10006180,
            Self::PowerStatusSecond => 0x10006184,
            Self::AsyncControl => 0x10006334,
            Self::MfgControl => 0x10006338,
            Self::Core0Control => 0x1000633c,
            Self::Core1Control => 0x10006340,
            Self::BusProtection => 0x10001228,
            Self::BusProtectionSecond => 0x10001258,
            Self::WayControl => 0x10001200,
            Self::ClockMux => 0x10000050,
            Self::PllControl => 0x1000c240,
            Self::PllFrequency => 0x1000c244,
            Self::PllPower => 0x1000c24c,
        }
    }
    pub const fn label(self) -> &'static str {
        match self {
            Self::PowerStatus => "PWR 1",
            Self::PowerStatusSecond => "PWR 2",
            Self::AsyncControl => "ASYNC",
            Self::MfgControl => "MFG",
            Self::Core0Control => "CORE 0",
            Self::Core1Control => "CORE 1",
            Self::BusProtection => "BUS 1",
            Self::BusProtectionSecond => "BUS 2",
            Self::WayControl => "WAY",
            Self::ClockMux => "MUX",
            Self::PllControl => "PLL CTRL",
            Self::PllFrequency => "PLL FREQ",
            Self::PllPower => "PLL PWR",
        }
    }
}

pub const RAILS: [(Field, &str); 10] = [
    (Field::ChipId, "PMIC ID"),
    (Field::GpuSramEnable, "SRAM EN"),
    (Field::GpuSramActual, "SRAM DA"),
    (Field::GpuSramVoltage, "SRAM VOL"),
    (Field::VprocEnable, "VPROC EN"),
    (Field::VprocActual, "VPROC DA"),
    (Field::VprocVoltage, "VPROC VOL"),
    (Field::VcoreEnable, "VCORE EN"),
    (Field::VcoreActual, "VCORE DA"),
    (Field::VcoreVoltage, "VCORE VOL"),
];

pub trait Registers {
    fn read(&mut self, register: Register) -> u32;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub registers: [u32; 13],
    pub rails: [Result<u16, pwrap::Error>; 10],
    /// Both status words were unchanged when sampled again after the rails.
    pub stable: bool,
}
impl Snapshot {
    /// The exact inherited clock point observed on the selected board. It
    /// permits requesting the rail lease, not reading the unpowered GPU.
    pub fn identity_clock_point(self) -> bool {
        self.stable
            && self.registers[..2].iter().all(|v| v & 0xc0800010 == 0)
            && self.registers[2..6].iter().all(|v| v & 0x1f == 0x12)
            && self.registers[9] & 0x83000000 == 0x01000000
            && self.registers[10] & 1 == 1
            && self.registers[11] & 0x073fffff == 0x0213b13b
            && self.registers[12] & 3 == 1
    }
    pub fn capture(
        bus: &mut impl Registers,
        pmic: &mut impl pwrap::Registers,
        clock: &mut impl Counter,
        hz: u64,
    ) -> Self {
        let registers = Register::ALL.map(|r| bus.read(r));
        let mut reader = Reader::default();
        let mut rails = [Err(pwrap::Error::Identity); 10];
        rails[0] = reader.read(pmic, clock, hz, Field::ChipId);
        if rails[0] == Ok(0x5640) {
            for (slot, (field, _)) in rails[1..].iter_mut().zip(&RAILS[1..]) {
                *slot = reader.read(pmic, clock, hz, *field);
            }
        }
        let first = bus.read(Register::PowerStatus);
        let second = bus.read(Register::PowerStatusSecond);
        Self {
            registers,
            rails,
            stable: first == registers[0] && second == registers[1],
        }
    }

    /// Compact public receipt, not a GPU identity or a safe-access decision.
    /// Low nibble: async/MFG/core0/core1 observed on in BOTH status words.
    /// Bit 4: unchanged status words; bit 5: status disagreement; bit 6: PMIC
    /// fields complete; bit 7: invalid all-ones status. The last two bytes are
    /// the SRAM and VPROC actual state words (not inferred voltage readings).
    pub fn receipt(self) -> u32 {
        let both = self.registers[0] & self.registers[1];
        let mask = (1 << 23) | (1 << 4) | (1 << 31) | (1 << 30);
        let mut bits = 0;
        for (i, shift) in [23, 4, 31, 30].into_iter().enumerate() {
            bits |= ((both >> shift) & 1) << i;
        }
        bits |= u32::from(self.stable) << 4;
        bits |= u32::from((self.registers[0] ^ self.registers[1]) & mask != 0) << 5;
        bits |= u32::from(self.rails.iter().all(Result::is_ok)) << 6;
        bits |= u32::from(self.registers[..2].contains(&u32::MAX)) << 7;
        bits | (u32::from(self.rails[2].unwrap_or(0xffff) & 255) << 8)
            | (u32::from(self.rails[5].unwrap_or(0xffff) & 255) << 16)
    }
}
