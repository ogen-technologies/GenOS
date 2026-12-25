//! Preparation for k63v2_64_bsp only. No platform registration or MMIO access.
//! Firmware observations are checked inputs, never proof of hardware ownership.
#![no_std]
#![forbid(unsafe_code)]
pub mod runtime_trial;

pub mod backlight;
pub mod boot;
pub mod charger_observation;
pub mod diagnostic;
pub mod entropy;
pub mod eta6963;
pub mod gpu;
pub mod i2c;
pub mod interrupts;
pub mod memory;
pub mod msdc;
pub mod paging;
pub mod pwrap;
pub mod retained;
pub mod scanout;
pub mod thermal;
pub mod touch;
pub mod uart;
pub mod usb_diag;
pub mod watchdog;

#[path = "../../handoff.rs"]
pub mod handoff;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Firmware(gen_boot::Error),
    Identity,
    EntryState,
    Bounds,
    Conflict,
    Limit,
    UnresolvedReservations,
}

impl From<gen_boot::Error> for Error {
    fn from(value: gen_boot::Error) -> Self {
        Self::Firmware(value)
    }
}
