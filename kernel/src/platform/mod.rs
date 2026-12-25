//! Board selection only. Registering a target requires an implemented support
//! package, linker layout and verified firmware handoff, not a marketing name.
include!(concat!(env!("OUT_DIR"), "/active_device.rs"));
pub type Console = <Active as gen_hal::Platform>::Console;
pub type Display = <Active as gen_hal::Platform>::Display;
pub type Input = <Active as gen_hal::Platform>::Input;
pub type Interrupts = <Active as gen_hal::Platform>::Interrupts;
pub type Block = <Active as gen_hal::Platform>::Block;
pub type Entropy = <Active as gen_hal::Platform>::Entropy;
pub type Wifi = <Active as gen_hal::ConnectivityPlatform>::Wifi;
pub type Bluetooth = <Active as gen_hal::ConnectivityPlatform>::Bluetooth;
pub type Usb = <Active as gen_hal::ConnectivityPlatform>::Usb;
pub type Modem = <Active as gen_telephony::Platform>::Modem;
pub type Euicc = <Active as gen_telephony::esim::service::DevicePlatform>::Euicc;

#[cfg(feature = "graphics-selftest")]
pub use implementation::graphics_probe;
#[cfg(any(feature = "update-selftest", feature = "update-health-selftest"))]
pub use implementation::update_selftest;
